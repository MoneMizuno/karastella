//! 「編輯曲目資訊」的「一併更新顯示行」（design/dialogs §6）：勾了才動、一定先開影響預覽，套用之後歌詞表那幾行跟著改、
//! 一次復原。用 Slint 的測試後端，不開視窗、不碰螢幕。名字都是編的。
#![cfg(kt_studio)]

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::session::Session;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::settings::Settings;
use karastella_ui_slint::studio_meta;
use slint::Model;

const TEXT: &str = "[ti:樣本曲]\n[00:00.00]樣本曲\n[00:01.00]作詞：某甲\n[00:02.00]作曲・編曲：某乙\n\
    [00:05.00]<00:05.00>春<00:05.40>の<00:05.70>雨<00:06.20>\n";

fn session() -> Session {
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let mut settings = Settings::default();
    settings.conventions.recognize_info = true;
    let req = OpenRequest {
        bytes: TEXT.as_bytes().to_vec(),
        ext: "lrc".into(),
        ..OpenRequest::default()
    };
    let opened = open_lyrics(&host, &settings, &req).unwrap();
    Session::from_opened(opened, TEXT.as_bytes().to_vec())
}

#[test]
fn display_lines_follow_only_when_asked_and_after_a_preview() {
    i_slint_backend_testing::init_no_event_loop();
    let s = Rc::new(RefCell::new(session()));
    let impact = Rc::new(RefCell::new(
        None::<karastella_ui_slint::StudioImpactDialog>,
    ));
    let (of, keep) = (s.clone(), impact.clone());
    let meta = studio_meta::Meta::new(studio_meta::Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut of.borrow_mut());
            true
        }),
        setting: Rc::new(|_, _| None),
        tapping: Rc::new(|| false),
        changed: Rc::new(|| {}),
        status: Rc::new(|_| {}),
        keep_impact: Rc::new(move |d| *keep.borrow_mut() = Some(d)),
    });
    let lines = || s.borrow().info_lines();
    assert_eq!(lines(), ["樣本曲", "作詞：某甲", "作曲・編曲：某乙"]);

    // 沒有勾：直接套用，顯示行不動
    meta.open_edit();
    let d = meta.edit_dialog().unwrap();
    assert!(d.get_can_update() && !d.get_update_lines());
    d.set_album("某專輯".into());
    d.invoke_credit_value(0, "某丙".into());
    d.invoke_apply();
    assert!(impact.borrow().is_none());
    assert_eq!(lines()[1], "作詞：某甲");
    s.borrow_mut().undo().unwrap();

    // 勾了：先預覽——改作詞那一行；作曲改了、編曲沒改的那一行不動、列出來
    meta.open_edit();
    let d = meta.edit_dialog().unwrap();
    d.set_update_lines(true);
    d.invoke_credit_value(0, "某丙".into());
    d.invoke_credit_value(1, "某丁".into());
    d.invoke_apply();
    assert_eq!(lines()[1], "作詞：某甲", "還在預覽：還沒動");
    let p = impact.borrow_mut().take().expect("先開影響預覽");
    let rows: Vec<_> = p.get_rows().iter().collect();
    assert!(
        rows.iter()
            .any(|r| r.before == "作詞：某甲" && r.after == "作詞：某丙"),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|r| r.before == "作曲・編曲：某乙"),
        "{rows:?}"
    );
    p.invoke_apply();
    assert_eq!(lines(), ["樣本曲", "作詞：某丙", "作曲・編曲：某乙"]);
    // 一次復原：欄位與顯示行一起回來
    s.borrow_mut().undo().unwrap();
    assert_eq!(lines()[1], "作詞：某甲");
    assert_eq!(s.borrow().meta_spec().credits[0].value, "某甲");
}
