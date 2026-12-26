//! 「關於」的內文（Qt 版 `karastella_studio/about.py`；docs/design/branding.md §5）：Studio 與桌面歌詞共用
//! （桌面歌詞）。名稱與版本從核心 `brand` 取；建置號程式取不到，不顯示（PV-484）。

use karastella_core::brand;
#[cfg(any(not(target_os = "android"), kt_studio_ui))]
use slint::ComponentHandle;

/// 名稱、zh-TW 官方建置的中文名稱、版本、是不是官方建置、一句說明（一行一項）。
#[must_use]
pub fn body(app: brand::App) -> String {
    let lang = crate::codes::language();
    let mut lines = vec![brand::english(app).to_string()];
    if let Some(c) = brand::chinese_line(app, lang) {
        lines.push(c.to_string());
    }
    let (v, release) = brand::version_label();
    lines.push(if release {
        crate::tf("About", "版本 {0}", &[&v])
    } else {
        crate::tf("About", "版本 {0}（開發版）", &[&v])
    });
    lines.push(if brand::official() {
        crate::tc("About", "", "官方建置")
    } else {
        crate::tc(
            "About",
            "",
            "非官方建置：這是從原始碼建置的版本，不是 Karastella 的官方發行版。",
        )
    });
    lines.push(match app {
        brand::App::Lyrics => crate::tc(
            "About",
            "",
            "播放器播放時，將逐字歌詞顯示於桌面。授權：MIT／Apache-2.0。",
        ),
        _ => crate::tc(
            "About",
            "",
            "動態（逐字）歌詞編輯器。授權：MIT／Apache-2.0。",
        ),
    });
    lines.join("\n")
}

/// 畫面用：第一行（名稱，大字）與其餘（版本、建置、說明）。
#[must_use]
pub fn split(text: &str) -> (String, String) {
    match text.split_once('\n') {
        Some((h, rest)) => (h.to_string(), rest.to_string()),
        None => (text.to_string(), String::new()),
    }
}

/// 桌面歌詞的關於視窗（系統匣「關於 {lyrics}」）：建好、填好字，「關閉」與 Esc／Enter 收起來。
/// 只在電腦版（Android 的畫面不含 panel.slint 的元件；Android 的關於在播放器自己的選單）。
///
/// # Errors
/// 畫面建不起來時（Slint 的平台錯誤）。
#[cfg(not(target_os = "android"))]
pub fn lyrics_window() -> Result<crate::LyricsAboutWindow, slint::PlatformError> {
    let w = crate::LyricsAboutWindow::new()?;
    w.set_window_title(crate::tc("About", "", "關於 {lyrics}").into());
    let (heading, rest) = split(&body(brand::App::Lyrics));
    w.set_heading(heading.into());
    w.set_body(rest.into());
    w.set_close_text(crate::tc("Help", "", "關閉").into());
    let weak = w.as_weak();
    w.on_close_clicked(move || {
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
    });
    // 第三方授權、隱私說明（Qt 版 about.py 的兩顆鈕；內容和 Studio 的說明選單同一份，PV-492）
    let plain = crate::plain;
    w.set_licenses_text(plain(&crate::tc("About", "", "第三方授權(&L)…")).into());
    w.set_privacy_text(plain(&crate::tc("About", "", "隱私說明(&P)…")).into());
    let lic: std::rc::Rc<std::cell::RefCell<Option<crate::StudioLicensesWindow>>> =
        std::rc::Rc::default();
    w.on_licenses_clicked(move || {
        if lic.borrow().is_none() {
            match licenses_window() {
                Ok(l) => *lic.borrow_mut() = Some(l),
                Err(e) => println!("關於：授權清單打不開（{e}）"),
            }
        }
        if let Some(l) = lic.borrow().as_ref() {
            let _ = l.show();
            println!("關於：授權與第三方聲明");
        }
    });
    let txt: std::rc::Rc<std::cell::RefCell<Option<crate::StudioHelpWindow>>> =
        std::rc::Rc::default();
    w.on_privacy_clicked(move || {
        if txt.borrow().is_none() {
            match privacy_window() {
                Ok(h) => *txt.borrow_mut() = Some(h),
                Err(e) => println!("關於：隱私說明打不開（{e}）"),
            }
        }
        if let Some(h) = txt.borrow().as_ref() {
            let _ = h.show();
            println!("關於：隱私說明");
        }
    });
    Ok(w)
}

/// 打開授權與第三方聲明（Android 的播放器；和對話框一樣疊在同一個視窗上）。
#[cfg(all(target_os = "android", kt_studio_ui))]
pub fn show_licenses() {
    thread_local! {
        static OPEN: std::cell::RefCell<Option<crate::StudioLicensesWindow>> =
            const { std::cell::RefCell::new(None) };
    }
    // 每次重建：介面語言可能換過
    match licenses_window() {
        Ok(w) => {
            let weak = w.as_weak();
            w.on_close_clicked(move || {
                if let Some(w) = weak.upgrade() {
                    let _ = crate::window_stack::hide(&w);
                }
            });
            let _ = crate::window_stack::show(&w);
            OPEN.with(|o| *o.borrow_mut() = Some(w));
        }
        Err(e) => crate::say!("授權與第三方聲明：畫面打不開（{e}）"),
    }
}

/// 授權與第三方聲明（和 Studio「說明 ▸ 授權與第三方聲明」同一個畫面、同一份 `licenses.json`）。
#[cfg(any(not(target_os = "android"), kt_studio_ui))]
fn licenses_window() -> Result<crate::StudioLicensesWindow, slint::PlatformError> {
    use crate::notices::{license_label, license_text, load_licenses};
    use slint::{ModelRc, SharedString, VecModel};
    let tl = |s: &str| crate::tc("Licenses", "", s);
    let w = crate::StudioLicensesWindow::new()?;
    w.set_window_title(tl("授權與第三方聲明").into());
    w.set_intro(
        tl("{app} 以 MIT 或 Apache-2.0 授權。介面用 Slint，依 Slint 的免版稅授權 2.0 使用（署名在「說明 ▸ 關於」）。各套件的授權全文在下面。")
            .into(),
    );
    w.set_copy_text(tl("複製(&C)").into());
    w.set_close_text(tl("關閉").into());
    let data = std::rc::Rc::new(load_licenses(crate::notices::licenses_dir().as_deref()));
    match data.as_ref() {
        None => {
            w.set_entries(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
            w.set_current(-1);
            w.set_text(
                tl("授權清單尚未產生（開發版：請在工作區執行 cargo xtask studio）。").into(),
            );
        }
        Some(d) => {
            let labels: Vec<SharedString> = d["entries"]
                .as_array()
                .map(|a| a.iter().map(|e| license_label(e).into()).collect())
                .unwrap_or_default();
            w.set_entries(ModelRc::new(VecModel::from(labels)));
            w.set_current(0);
            w.set_text(license_text(d, 0).into());
        }
    }
    let (weak, d2) = (w.as_weak(), data.clone());
    w.on_select(move |i| {
        if let (Some(w), Some(d)) = (weak.upgrade(), d2.as_ref().as_ref()) {
            w.set_current(i);
            w.set_text(license_text(d, usize::try_from(i).unwrap_or(0)).into());
        }
    });
    let weak = w.as_weak();
    w.on_copy(move || {
        if let Some(w) = weak.upgrade() {
            let _ = crate::shell::set_clipboard_text(&w.get_text());
        }
    });
    let weak = w.as_weak();
    w.on_close_clicked(move || {
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
    });
    Ok(w)
}

/// 隱私說明（和 Studio「說明 ▸ 隱私說明」同一份文字；介面語言照目前的）。
#[cfg(not(target_os = "android"))]
fn privacy_window() -> Result<crate::StudioHelpWindow, slint::PlatformError> {
    let th = |s: &str| crate::tc("Help", "", s);
    let w = crate::StudioHelpWindow::new()?;
    let text = crate::notices::privacy_shown(crate::codes::language());
    w.set_name("help.privacy".into());
    w.set_window_title(th("隱私說明").into());
    w.set_intro("".into());
    w.set_list_mode(false);
    w.set_text(text.into());
    w.set_extra_text("".into());
    w.set_copy_text(th("複製(&C)").into());
    w.set_close_text(th("關閉").into());
    let weak = w.as_weak();
    w.on_copy(move || {
        if let Some(w) = weak.upgrade() {
            let _ = crate::shell::set_clipboard_text(&w.get_text());
        }
    });
    let weak = w.as_weak();
    w.on_close_clicked(move || {
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
    });
    Ok(w)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn body_names_the_app_and_says_unofficial() {
        // 測試是開發版：中性名稱、沒有中文名稱那一行、版本標開發版、寫明不是官方發行版
        let l = body(brand::App::Lyrics);
        let lines: Vec<&str> = l.lines().collect();
        assert_eq!(lines[0], "Desktop Lyrics");
        assert!(lines[1].contains("開發版"));
        assert!(lines[2].contains("Karastella"));
        assert!(lines[3].contains("桌面"));
        let s = body(brand::App::Studio);
        assert_eq!(s.lines().next(), Some("Lyric Studio"));
        assert!(s.lines().last().unwrap().contains("編輯器"));
    }
}
