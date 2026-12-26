//! Alt＋字母（助記符；kit.slint 的 Mn、KButton、KRadio、KCheck、KDialog）：用「打點時自動補停留字元」的說明對話框驗——
//! Alt＋O＝按「開啟(&O)」、Alt＋E＝選「離開打點模式時列出…(&E)」、Alt＋N＝切換「不再提醒(&N)」、Alt＋C＝「確認（先不開）(&C)」；
//! 沒按 Alt 只按字母不算；畫面上的字拿掉「&」（中文留著「(O)」）。用 Slint 自己的測試後端，按鍵照真的鍵盤事件送。
//! 同一個畫面字母重複時照 Qt（PV-501）：不按下去，只移焦點（對齊對話框的「複製(&C)」「關閉(&C)」）。
//! 按一次分兩步（先數、再做），第二步由 KDialog 的計時器觸發，所以每按一次推進一點假時間。
#![cfg(all(kt_studio, not(target_os = "android")))]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use karastella_ui_slint::StudioAutofillIntro;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

fn key(w: &slint::Window, k: impl Into<SharedString>, down: bool) {
    let text = k.into();
    let ev = if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    };
    w.dispatch_event(ev);
}

/// 按住 Alt 按一下 `c`，再讓第二步的計時器跑掉。
fn alt_on(w: &slint::Window, c: &str) {
    key(w, Key::Alt, true);
    key(w, c, true);
    key(w, c, false);
    key(w, Key::Alt, false);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
}

fn alt(d: &StudioAutofillIntro, c: &str) {
    alt_on(d.window(), c);
}

fn dialog() -> (StudioAutofillIntro, Rc<Cell<u32>>, Rc<Cell<u32>>) {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::studio_autofill::shot().expect("建得了對話框");
    let (enable, confirm) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    {
        let e = enable.clone();
        d.on_enable(move || e.set(e.get() + 1));
        let c = confirm.clone();
        d.on_confirm(move || c.set(c.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    (d, enable, confirm)
}

/// Enter＝按主要按鈕、Esc＝按標題列的 ✕（design/dialogs §0；全部對話框共用 KDialog 的這一段）。
#[test]
fn enter_presses_the_primary_button_and_escape_closes() {
    let (d, enable, confirm) = dialog();
    let tick = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
    key(d.window(), Key::Return, true);
    key(d.window(), Key::Return, false);
    tick();
    assert_eq!(
        (enable.get(), confirm.get()),
        (1, 0),
        "Enter 按「開啟」一次"
    );
    // 按著 Ctrl、Alt 的不算
    key(d.window(), Key::Control, true);
    key(d.window(), Key::Return, true);
    key(d.window(), Key::Return, false);
    key(d.window(), Key::Control, false);
    tick();
    assert_eq!(enable.get(), 1);
    let closed = Rc::new(Cell::new(0));
    let c = closed.clone();
    d.global::<karastella_ui_slint::KStack>()
        .on_close(move || c.set(c.get() + 1));
    key(d.window(), Key::Escape, true);
    key(d.window(), Key::Escape, false);
    assert_eq!(closed.get(), 1, "Esc 關掉一次");
    assert_eq!((enable.get(), confirm.get()), (1, 0), "Esc 不按按鈕");
}

/// 單行的輸入框裡按 Enter：框先收到，再按主要按鈕；主要按鈕停用時不按。
#[test]
fn enter_in_a_line_edit_reaches_the_primary_button() {
    use i_slint_backend_testing::ElementRoot;
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioKanaLineDialog::new().expect("建得了對話框");
    let applied = Rc::new(Cell::new(0));
    let a = applied.clone();
    d.on_apply(move || a.set(a.get() + 1));
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let edit = d
        .root_element()
        .query_descendants()
        .match_accessible_role(i_slint_backend_testing::AccessibleRole::TextInput)
        .find_all()
        .into_iter()
        .next_back()
        .expect("輸入假名的框");
    edit.mock_single_click(slint::platform::PointerEventButton::Left);
    key(d.window(), "か", true);
    key(d.window(), "か", false);
    let enter = || {
        key(d.window(), Key::Return, true);
        key(d.window(), Key::Return, false);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
    };
    d.set_can_apply(false);
    enter();
    assert_eq!(applied.get(), 0, "「套用」停用時不做");
    d.set_can_apply(true);
    enter();
    assert_eq!(applied.get(), 1, "在輸入框裡按 Enter 也套用一次");
}

#[test]
fn alt_letters_press_buttons_radios_and_checkboxes() {
    let (d, enable, confirm) = dialog();
    assert_eq!(d.get_mode(), 0);
    alt(&d, "e");
    assert_eq!(d.get_mode(), 1, "Alt＋E 選到第二項");
    alt(&d, "t");
    assert_eq!(d.get_mode(), 0, "Alt＋T 選回第一項");
    assert!(!d.get_never());
    alt(&d, "n");
    assert!(d.get_never(), "Alt＋N 勾起「不再提醒」");
    alt(&d, "N");
    assert!(!d.get_never(), "大寫也一樣、再按一次取消");
    alt(&d, "o");
    assert_eq!(enable.get(), 1, "Alt＋O＝開啟");
    alt(&d, "c");
    assert_eq!(confirm.get(), 1, "Alt＋C＝確認（先不開）");
}

#[test]
fn letters_without_alt_do_nothing() {
    let (d, enable, confirm) = dialog();
    for c in ["o", "e", "n", "c"] {
        key(d.window(), c, true);
        key(d.window(), c, false);
    }
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
    assert_eq!(
        (enable.get(), confirm.get(), d.get_mode(), d.get_never()),
        (0, 0, 0, false)
    );
}

#[test]
fn a_repeated_letter_moves_focus_instead_of_pressing() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::studio_align::shot_dialog().expect("建得了對齊對話框");
    d.set_can_copy_groups(true);
    let (copied, closed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    {
        let c = copied.clone();
        d.on_copy_groups(move || c.set(c.get() + 1));
        let c = closed.clone();
        d.on_close_clicked(move || c.set(c.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    // 「複製(&C)」「關閉(&C)」同字母：按兩次都只移焦點，兩顆都不按下去（Qt 的做法）
    alt_on(d.window(), "c");
    alt_on(d.window(), "c");
    assert_eq!((copied.get(), closed.get()), (0, 0), "同字母時不按下去");
}

/// 欄位前面的標籤（KBuddy，同 Qt 的 setBuddy）：Alt＋標籤的字母＝焦點移到那個欄位（接著打的字進那一欄），不按任何按鈕。
#[test]
fn a_field_label_letter_moves_focus_to_its_field() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioFindDialog::new().expect("建得了尋找與取代");
    karastella_ui_slint::studio_find::texts(&d, true);
    let pressed = Rc::new(Cell::new(0));
    {
        let p = pressed.clone();
        d.on_find_next(move || p.set(p.get() + 1));
        let p = pressed.clone();
        d.on_replace_one(move || p.set(p.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "w");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(
        d.get_replacement(),
        "x",
        "Alt＋W：「取代為(W)」的欄位拿到焦點"
    );
    assert_eq!(d.get_query(), "");
    alt_on(w, "n");
    key(w, "y", true);
    key(w, "y", false);
    assert_eq!(d.get_query(), "y", "Alt＋N：「尋找(N)」的欄位拿到焦點");
    assert_eq!(pressed.get(), 0, "標籤的字母不按任何按鈕");
    let labels: Vec<String> = slint::Model::iter(&d.get_labels())
        .map(|s| s.to_string())
        .collect();
    assert!(labels[1].contains("&W"), "標籤留著助記符：{labels:?}");
}

/// 匯出對話框（PV-502 第二批）：「檔案(I)」的 Alt＋I 之後打的字進檔案欄；「讀音(R)」的 Alt＋R 之後按 ↓ 換讀音的下拉；
/// 都不按「匯出」「瀏覽」。
#[test]
fn export_field_labels_move_focus_to_their_fields() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioExportDialog::new().expect("建得了匯出對話框");
    karastella_ui_slint::studio_export::dialog_texts(&d);
    let items: Vec<SharedString> = ["甲", "乙", "丙"].iter().map(|s| (*s).into()).collect();
    d.set_readings(slint::ModelRc::from(items.as_slice()));
    d.set_reading_index(0);
    let pressed = Rc::new(Cell::new(0));
    {
        let p = pressed.clone();
        d.on_do_export(move || p.set(p.get() + 1));
        let p = pressed.clone();
        d.on_browse(move || p.set(p.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "i");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(d.get_path(), "x", "Alt＋I：「檔案(I)」的欄位拿到焦點");
    alt_on(w, "r");
    key(w, Key::DownArrow, true);
    key(w, Key::DownArrow, false);
    assert_eq!(
        d.get_reading_index(),
        1,
        "Alt＋R：焦點在讀音的下拉，↓ 換到下一項"
    );
    assert_eq!(d.get_path(), "x", "↓ 沒有進檔案欄");
    assert_eq!(pressed.get(), 0, "標籤的字母不按任何按鈕");
}

/// 讀音表的新增讀音（PV-502 第三批）：Alt＋R 之後打的字進「讀音(R)」、Alt＋S 之後打的字進「寫法(S)」；不按「確定」。
#[test]
fn reading_pair_labels_move_focus_to_their_fields() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::studio_readingtable::shot_pair("", "").expect("建得了新增讀音");
    let ok = Rc::new(Cell::new(0));
    {
        let o = ok.clone();
        d.on_ok(move || o.set(o.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "r");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(d.get_reading(), "x", "Alt＋R：「讀音(R)」的欄位拿到焦點");
    alt_on(w, "s");
    key(w, "y", true);
    key(w, "y", false);
    assert_eq!(
        d.get_surface(),
        "y",
        "Alt＋S：「寫法(S)」的欄位拿到焦點（焦點原本在文字框裡也照樣按得到）"
    );
    assert_eq!(ok.get(), 0, "標籤的字母不按「確定」");
}

/// 軌設定與演唱者（PV-502 第四批）：Alt＋N、Alt＋L 之後打的字進「名稱(N)」「語言(L)」；演唱者的 Alt＋R 進「讀音(R)」；不按「確定」。
#[test]
fn track_and_singer_labels_move_focus_to_their_fields() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioTrackDialog::new().expect("建得了軌設定");
    d.set_text(karastella_ui_slint::TrackText {
        name: "名稱(&N)：".into(),
        lang: "語言(&L)：".into(),
        role: "種類(&K)：".into(),
        scheme: "拼寫系統(&S)：".into(),
        part: "預設聲部(&P)：".into(),
        order: "排序（第幾條）(&O)：".into(),
        apply: "確定".into(),
        cancel: "取消".into(),
        ..Default::default()
    });
    let applied = Rc::new(Cell::new(0));
    {
        let a = applied.clone();
        d.on_apply(move || a.set(a.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "l");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(d.get_lang(), "x", "Alt＋L：「語言(L)」的欄位拿到焦點");
    alt_on(w, "n");
    key(w, "y", true);
    key(w, "y", false);
    assert_eq!(d.get_name(), "y", "Alt＋N：「名稱(N)」的欄位拿到焦點");
    assert_eq!(applied.get(), 0, "標籤的字母不按「確定」");

    let s = karastella_ui_slint::StudioSingerEditDialog::new().expect("建得了演唱者");
    s.set_text(karastella_ui_slint::SingerEditText {
        name: "名稱(&N)：".into(),
        reading: "讀音(&R)：".into(),
        kind: "種類(&K)：".into(),
        color: "顏色(&C)：".into(),
        apply: "確定".into(),
        cancel: "取消".into(),
        ..Default::default()
    });
    s.show().expect("顯示得了");
    s.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = s.window();
    alt_on(w, "r");
    key(w, "z", true);
    key(w, "z", false);
    assert_eq!(s.get_reading(), "z", "Alt＋R：「讀音(R)」的欄位拿到焦點");
}

/// ルビ與曲目資訊（PV-502 第五批）：ルビ的 Alt＋R 之後打的字進「讀音(R)」；曲目資訊的 Alt＋L、Alt＋T 之後打的字進
/// 「專輯(L)」「標題(T)」；都不按「套用」。
#[test]
fn ruby_and_meta_labels_move_focus_to_their_fields() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioRubyDialog::new().expect("建得了ルビ");
    d.set_text(karastella_ui_slint::RubyText {
        from: "從第(&F)".into(),
        to: "字到第(&T)".into(),
        reading: "讀音(&R)：".into(),
        apply: "套用(&A)".into(),
        cancel: "取消".into(),
        ..Default::default()
    });
    d.set_char_count(3);
    let applied = Rc::new(Cell::new(0));
    {
        let a = applied.clone();
        d.on_apply(move || a.set(a.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "r");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(d.get_reading(), "x", "Alt＋R：「讀音(R)」的欄位拿到焦點");
    assert_eq!(applied.get(), 0, "標籤的字母不按「套用」");

    let m = karastella_ui_slint::StudioMetaDialog::new().expect("建得了曲目資訊");
    m.set_text(karastella_ui_slint::MetaText {
        name: "標題(&T)：".into(),
        display: "顯示標題(&D)：".into(),
        artists: "演唱者（一行一位）(&S)：".into(),
        album: "專輯(&L)：".into(),
        ..Default::default()
    });
    let applied = Rc::new(Cell::new(0));
    {
        let a = applied.clone();
        m.on_apply(move || a.set(a.get() + 1));
    }
    m.show().expect("顯示得了");
    m.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = m.window();
    alt_on(w, "l");
    key(w, "y", true);
    key(w, "y", false);
    assert_eq!(m.get_album(), "y", "Alt＋L：「專輯(L)」的欄位拿到焦點");
    alt_on(w, "t");
    key(w, "z", true);
    key(w, "z", false);
    assert_eq!(m.get_name(), "z", "Alt＋T：「標題(T)」的欄位拿到焦點");
    assert_eq!(applied.get(), 0, "標籤的字母不按「套用」");
}

/// 批次轉檔（PV-502 第六批）：Alt＋M 之後按 ↓ 換輸出格式（M 只有這一個）。「輸出位置(O)」和按鈕列的「開啟輸出所在資料夾(O)」
/// 同字母（Rust 版把 Qt 右鍵選單的幾項排成按鈕列）：照 PV-501 輪流——按第一下焦點到按鈕、第二下到欄位，接著打的字進欄位；
/// 都不按「開始」，也不開資料夾。
#[test]
fn batch_form_labels_move_focus_to_their_fields() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::studio_batch::shot_dialog().expect("建得了批次轉檔");
    d.set_folder("".into());
    d.set_format_index(0);
    let pressed = Rc::new(Cell::new(0));
    {
        let s = pressed.clone();
        d.on_start_or_stop(move || s.set(s.get() + 1));
        let s = pressed.clone();
        d.on_open_output(move || s.set(s.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "m");
    key(w, Key::DownArrow, true);
    key(w, Key::DownArrow, false);
    assert_eq!(
        d.get_format_index(),
        1,
        "Alt＋M：焦點在輸出格式的下拉，↓ 換到下一項"
    );
    alt_on(w, "o");
    alt_on(w, "o");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(
        d.get_folder(),
        "x",
        "Alt＋O 兩下：輪到「輸出位置(O)」的欄位"
    );
    assert_eq!(pressed.get(), 0, "標籤的字母、重複的字母都不按下去");
}

/// 整段平移（PV-502 第七批）：Alt＋D 把焦點移到「位移(D)」的數字框，接著按 ↑ 加一格；不按「套用」。
#[test]
fn transform_offset_label_moves_focus_to_the_number() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioTransformDialog::new().expect("建得了整段平移");
    let labels: Vec<SharedString> = [
        "範圍：",
        "位移（正值＝延後）(&D)：",
        " ms",
        "會動哪些時間：",
        "",
        "",
    ]
    .iter()
    .map(|s| (*s).into())
    .collect();
    d.set_labels(slint::ModelRc::from(labels.as_slice()));
    let edited = Rc::new(Cell::new(i32::MIN));
    let applied = Rc::new(Cell::new(0));
    {
        let e = edited.clone();
        d.on_delta_edited(move |v| e.set(v));
        let a = applied.clone();
        d.on_apply(move || a.set(a.get() + 1));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "d");
    key(w, Key::UpArrow, true);
    key(w, Key::UpArrow, false);
    assert_eq!(edited.get(), 1, "Alt＋D：焦點在位移的數字框，↑ 加一格");
    assert_eq!(applied.get(), 0, "標籤的字母不按「套用」");
}

/// 訊息框（手機版接實體鍵盤時）：剛出現的半秒不收 Enter；Tab、方向鍵走到別的按鈕，Enter、空白鍵按它；Esc＝取消。
#[test]
fn message_box_buttons_are_reachable_by_keyboard() {
    use std::cell::RefCell;
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioMessage::new().expect("訊息框");
    let names: Vec<SharedString> = vec!["取消".into(), "不儲存".into(), "儲存".into()];
    d.set_buttons(Rc::new(slint::VecModel::from(names)).into());
    d.set_primary(2);
    d.set_default_index(2);
    let got = Rc::new(RefCell::new(Vec::new()));
    {
        let g = got.clone();
        d.on_chosen(move |i| g.borrow_mut().push(i));
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    d.invoke_take_focus();
    let press = |k: Key| {
        key(d.window(), k, true);
        key(d.window(), k, false);
    };
    press(Key::Return);
    assert!(got.borrow().is_empty(), "開出它的那一下多按的 Enter 不算");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
    press(Key::Return);
    assert_eq!(*got.borrow(), [2], "還沒走動：按預設的那一個");
    press(Key::Tab);
    press(Key::Return);
    assert_eq!(*got.borrow(), [2, 0], "最後一個的下一個繞回第一個");
    press(Key::RightArrow);
    key(d.window(), " ", true);
    key(d.window(), " ", false);
    assert_eq!(*got.borrow(), [2, 0, 1]);
    press(Key::LeftArrow);
    press(Key::LeftArrow);
    press(Key::Return);
    assert_eq!(*got.borrow(), [2, 0, 1, 2]);
    press(Key::Escape);
    assert_eq!(*got.borrow(), [2, 0, 1, 2, 0]);
}

/// 選項的換頁鍵（lyrics-ui §1）：Ctrl+Tab、Ctrl+PgDn 下一頁，加 Shift 或 Ctrl+PgUp 上一頁；到頭繞回另一端。
/// 沒有分頁的對話框不受影響（同一個鍵照舊往下傳）。
#[test]
fn control_tab_steps_through_the_option_pages() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioOptionsDialog::new().expect("建得了選項");
    let pages: Vec<slint::StandardListViewItem> = ["甲", "乙", "丙"]
        .iter()
        .map(|s| slint::StandardListViewItem::from(*s))
        .collect();
    d.set_pages(slint::ModelRc::from(pages.as_slice()));
    let went = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let log = went.clone();
    d.on_page_changed(move |i| log.borrow_mut().push(i));
    d.show().expect("顯示得了");
    let w = d.window();
    w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    went.borrow_mut().clear();
    key(w, Key::Control, true);
    for (k, page) in [
        (Key::Tab, 1),
        (Key::PageDown, 2),
        (Key::Tab, 0),
        (Key::PageUp, 2),
    ] {
        key(w, k, true);
        key(w, k, false);
        assert_eq!(d.get_page(), page);
    }
    key(w, Key::Shift, true);
    key(w, Key::Backtab, true);
    key(w, Key::Backtab, false);
    key(w, Key::Shift, false);
    key(w, Key::Control, false);
    assert_eq!(d.get_page(), 1);
    assert_eq!(*went.borrow(), [1, 2, 0, 2, 1], "每換一頁通知一次");
    // 沒按 Ctrl 時，PgDn 照舊給清單自己用：往下選到最後一頁，再按一次不繞回來
    for _ in 0..2 {
        key(w, Key::PageDown, true);
        key(w, Key::PageDown, false);
        assert_eq!(d.get_page(), 2);
    }
}

/// 選項（PV-502 第八批）：每一列的欄位在各自的 if 裡，標籤經那一列的 want 叫它拿焦點——
/// Alt＋N 之後打的字進「名稱(N)」的文字欄、Alt＋E 之後按 ↓ 換「編碼(E)」的下拉；停用的列不動。
#[test]
fn options_field_labels_move_focus_to_their_fields() {
    use karastella_ui_slint::OptionField;
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioOptionsDialog::new().expect("建得了選項");
    let opts: Vec<SharedString> = ["甲", "乙", "丙"].iter().map(|s| (*s).into()).collect();
    let rows = vec![
        OptionField {
            idx: 0,
            kind: 4,
            label: "名稱(&N)：".into(),
            enabled: true,
            ..Default::default()
        },
        OptionField {
            idx: 1,
            kind: 0,
            label: "編碼(&E)：".into(),
            options: slint::ModelRc::from(opts.as_slice()),
            index: 0,
            enabled: true,
            ..Default::default()
        },
        OptionField {
            idx: 2,
            kind: 4,
            label: "停用(&U)：".into(),
            enabled: false,
            ..Default::default()
        },
    ];
    d.set_rows(slint::ModelRc::from(rows.as_slice()));
    let text = Rc::new(std::cell::RefCell::new(Vec::<(i32, String)>::new()));
    let picked = Rc::new(Cell::new(-1));
    {
        let t = text.clone();
        d.on_text_changed(move |i, v| t.borrow_mut().push((i, v.to_string())));
        let p = picked.clone();
        d.on_enum_changed(move |i, k| {
            if i == 1 {
                p.set(k);
            }
        });
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "n");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(
        text.borrow().last().cloned(),
        Some((0, "x".to_string())),
        "Alt＋N：「名稱(N)」的文字欄拿到焦點"
    );
    alt_on(w, "e");
    key(w, Key::DownArrow, true);
    key(w, Key::DownArrow, false);
    assert_eq!(
        picked.get(),
        1,
        "Alt＋E：焦點在「編碼(E)」的下拉，↓ 換到下一項"
    );
    alt_on(w, "u");
    key(w, "y", true);
    key(w, "y", false);
    assert!(
        text.borrow().iter().all(|(i, _)| *i != 2),
        "停用的列不拿焦點"
    );
}

/// 擴充外掛（PV-502 第九批）：兩個清單能拿鍵盤焦點——Alt＋G 到外掛清單（沒選時選第一列）、↓ 選下一列；
/// Alt＋P 到搜尋路徑清單（沒選時選第一個）。
#[test]
fn plugin_lists_take_focus_from_their_labels() {
    use karastella_ui_slint::{PluginRow, PluginsText};
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioPluginsDialog::new().expect("建得了擴充外掛");
    d.set_text(PluginsText {
        list: "外掛(&G)：".into(),
        paths: "搜尋路徑(&P)：".into(),
        ..Default::default()
    });
    let rows = vec![
        PluginRow::default(),
        PluginRow::default(),
        PluginRow::default(),
    ];
    d.set_rows(slint::ModelRc::from(rows.as_slice()));
    let paths: Vec<SharedString> = ["甲", "乙"].iter().map(|s| (*s).into()).collect();
    d.set_paths(slint::ModelRc::from(paths.as_slice()));
    let picked = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let path_picked = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    {
        let dd = d.as_weak();
        let p = picked.clone();
        d.on_pick(move |i| {
            p.borrow_mut().push(i);
            if let Some(d) = dd.upgrade() {
                d.set_current(i);
            }
        });
        let dd = d.as_weak();
        let p = path_picked.clone();
        d.on_pick_path(move |i| {
            p.borrow_mut().push(i);
            if let Some(d) = dd.upgrade() {
                d.set_path_current(i);
            }
        });
    }
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = d.window();
    alt_on(w, "g");
    key(w, Key::DownArrow, true);
    key(w, Key::DownArrow, false);
    assert_eq!(
        *picked.borrow(),
        vec![0, 1],
        "Alt＋G：選第一列、焦點在外掛清單，↓ 選下一列"
    );
    alt_on(w, "p");
    key(w, Key::End, true);
    key(w, Key::End, false);
    assert_eq!(
        *path_picked.borrow(),
        vec![0, 1],
        "Alt＋P：選第一個、焦點在搜尋路徑清單，End 到最後一個"
    );
}

/// 曲目資訊的「製作資訊(C)」（PV-502 第十批）：Alt＋C 把焦點移到表格——沒選時選第一列、焦點在那一列的角色下拉，↓ 換角色。
#[test]
fn credits_label_moves_focus_into_the_table() {
    use karastella_ui_slint::CreditRow;
    i_slint_backend_testing::init_no_event_loop();
    let m = karastella_ui_slint::StudioMetaDialog::new().expect("建得了曲目資訊");
    m.set_text(karastella_ui_slint::MetaText {
        credits: "製作資訊(&C)：".into(),
        ..Default::default()
    });
    let roles: Vec<SharedString> = ["甲", "乙", "丙"].iter().map(|s| (*s).into()).collect();
    m.set_roles(slint::ModelRc::from(roles.as_slice()));
    let rows = vec![CreditRow::default(), CreditRow::default()];
    m.set_credits(slint::ModelRc::from(rows.as_slice()));
    let changed = Rc::new(std::cell::RefCell::new(Vec::<(i32, i32)>::new()));
    {
        let c = changed.clone();
        m.on_credit_role(move |i, r| c.borrow_mut().push((i, r)));
    }
    m.show().expect("顯示得了");
    m.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let w = m.window();
    alt_on(w, "c");
    assert_eq!(m.get_selected(), 0, "Alt＋C：沒選時選第一列");
    key(w, Key::DownArrow, true);
    key(w, Key::DownArrow, false);
    assert_eq!(
        *changed.borrow(),
        vec![(0, 1)],
        "焦點在第一列的角色下拉，↓ 換到下一個角色"
    );
}

/// 主視窗的面板標籤（PV-502 最後一批）：讀音分頁的「整行假名(K)」——Alt＋K 之後打的字進整行假名的欄位；
/// 選單列頂層的字母（Alt＋F 等）留給選單列，不攔。
#[test]
fn main_window_panel_label_moves_focus_and_leaves_menu_letters() {
    use karastella_ui_slint::StudioReadingTab;
    i_slint_backend_testing::init_no_event_loop();
    let ui = karastella_ui_slint::StudioWindow::new().expect("建得了主視窗");
    ui.set_menu_letters("FEVLPTOH".into());
    ui.set_side_tab(1);
    let g = ui.global::<StudioReadingTab>();
    g.set_kana_label("整行假名(&K)".into());
    g.set_kana_enabled(true);
    let edits = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let e = edits.clone();
        g.on_edited(move |t| e.borrow_mut().push(t.to_string()));
    }
    ui.show().expect("顯示得了");
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    // 平常焦點在主視窗裡的某處（開檔後在歌詞表）：攔 Alt＋字母的那一層只看得到焦點在它裡面的鍵
    ui.invoke_focus_table();
    let w = ui.window();
    alt_on(w, "f");
    key(w, "y", true);
    key(w, "y", false);
    assert!(
        edits.borrow().is_empty(),
        "Alt＋F 是選單列的字母：不攔、焦點不跑到整行假名"
    );
    alt_on(w, "k");
    key(w, "x", true);
    key(w, "x", false);
    assert_eq!(
        ui.global::<StudioReadingTab>().get_kana(),
        "x",
        "Alt＋K：整行假名的欄位拿到焦點"
    );
}
