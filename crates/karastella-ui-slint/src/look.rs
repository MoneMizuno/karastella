//! 檢視 ▸ 外觀：跟隨系統／淺色／深色（Qt 版 Studio `viewprefs.py` 的 `set_appearance`；gui-style §2；設定鍵 `[general] appearance`）。
//!
//! 不自繪主題、不寫死顏色：Slint 的深淺色是整個行程一份（`SlintContext` 的 color scheme；Fluent 的 `Palette` 跟著它，
//! 主視窗與每個對話框都一樣），新視窗建立時由 winit 視窗的主題帶進來。所以：建立視窗的掛鉤帶指定的主題（[`select_backend`]），
//! 執行中切換時直接改那一份、把主視窗的標題列換成同一色（[`apply`]）。
//!
//! Windows 上的 winit 改過標題列主題之後不再跟著系統換，所以「跟隨系統」自己看系統的設定（登錄 `AppsUseLightTheme`）：
//! 切換的那一刻看一次，之後每 2 秒看一次、和畫面上的不一樣就跟著換（[`follow`]；PV-447）。

use std::sync::atomic::{AtomicU8, Ordering};

use slint::language::ColorScheme;
use slint::private_unstable_api::re_exports::WindowInner;

/// 設定檔的值（`[general] appearance`），順序就是 [`current`] 的編號。
pub const NAMES: [&str; 3] = ["system", "light", "dark"];

static NOW: AtomicU8 = AtomicU8::new(0);

/// 設定檔的值 → 編號（不認得時 `None`）。
#[must_use]
pub fn index_of(name: &str) -> Option<u8> {
    NAMES
        .iter()
        .position(|n| *n == name)
        .and_then(|i| u8::try_from(i).ok())
}

/// 換成第 `i` 種（0 跟隨系統、1 淺色、2 深色；之後建立的視窗都帶它）。
pub fn set(i: u8) {
    NOW.store(i.min(2), Ordering::Relaxed);
}

/// 目前的編號。
#[must_use]
pub fn current() -> u8 {
    NOW.load(Ordering::Relaxed)
}

/// 目前的設定檔值。
#[must_use]
pub fn name() -> &'static str {
    NAMES[usize::from(current())]
}

/// 系統現在是不是深色（Windows 讀登錄；其他平台問 winit 的視窗）。
fn system_dark(window: &slint::Window) -> bool {
    #[cfg(windows)]
    {
        let _ = window;
        karastella_shell::theme::dark_mode()
    }
    #[cfg(all(not(windows), not(target_os = "android")))]
    {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::window::Theme;
        window
            .with_winit_window(|w| {
                w.set_theme(None);
                w.theme()
            })
            .flatten()
            == Some(Theme::Dark)
    }
    // 問系統的設定，不問視窗：視窗的可能是上次選的固定深淺色
    #[cfg(target_os = "android")]
    {
        let _ = window;
        crate::intent::system_dark().unwrap_or(false)
    }
}

/// 建立視窗的掛鉤：新視窗帶目前選的主題（跟隨系統＝不指定）。在建立任何視窗之前叫；已經選過後端（測試後端）時不管。
#[cfg(not(target_os = "android"))]
pub fn select_backend() {
    let _ = crate::with_renderer(slint::BackendSelector::new())
        .with_winit_window_attributes_hook(|attrs| {
            use slint::winit_030::winit::window::Theme;
            attrs.with_theme(match current() {
                1 => Some(Theme::Light),
                2 => Some(Theme::Dark),
                _ => None,
            })
        })
        .select();
    crate::set_desktop_id(karastella_core::brand::App::Studio);
    // 系統的訊息框掛在 Studio 最上面那個視窗上：開著時那個視窗不能操作
    #[cfg(windows)]
    karastella_shell::alert::set_owner(crate::window_stack::top_hwnd);
}

/// 深淺色維持在選的那一種（Android 的播放器每秒叫一次）：系統切換深淺色時，Slint 一律換成系統的，選了固定的要換回來。
#[cfg(target_os = "android")]
pub fn keep(window: &slint::Window) {
    let dark = match current() {
        1 => false,
        2 => true,
        // 跟隨系統時 Slint 自己會換；問不到系統的設定就不動它
        _ => match crate::intent::system_dark() {
            Some(d) => d,
            None => return,
        },
    };
    let now = WindowInner::from_pub(window).context().color_scheme(None);
    if (now == ColorScheme::Dark) != dark {
        apply(window);
    }
}

/// 執行中切換：整個行程的深淺色換成目前選的那一種，`window` 的標題列也換。
pub fn apply(window: &slint::Window) {
    let dark = match current() {
        1 => false,
        2 => true,
        _ => system_dark(window),
    };
    WindowInner::from_pub(window)
        .context()
        .set_color_scheme(if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        });
    #[cfg(not(target_os = "android"))]
    {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::window::Theme;
        let t = if dark { Theme::Dark } else { Theme::Light };
        window.with_winit_window(|w| w.set_theme(Some(t)));
    }
}

/// 每隔一陣子叫一次：選的是「跟隨系統」、系統的深淺色和畫面上的不一樣時跟著換。換了回 true。
#[cfg(windows)]
pub fn follow(window: &slint::Window) -> bool {
    if !out_of_step(current(), system_dark(window), is_dark(window)) {
        return false;
    }
    apply(window);
    true
}

/// 要不要跟著系統換：（目前選的, 系統是深色, 畫面是深色）。
#[cfg(any(windows, test))]
fn out_of_step(choice: u8, system: bool, shown: bool) -> bool {
    choice == 0 && system != shown
}

/// 畫面現在用的是不是深色（測試印出來看）。
#[must_use]
pub fn is_dark(window: &slint::Window) -> bool {
    WindowInner::from_pub(window).context().color_scheme(None) == ColorScheme::Dark
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_follow_system_tracks_the_system() {
        assert!(out_of_step(0, true, false) && out_of_step(0, false, true));
        assert!(!out_of_step(0, true, true));
        assert!(!out_of_step(1, true, false) && !out_of_step(2, false, true));
    }

    #[test]
    fn names_round_trip() {
        for (i, n) in NAMES.iter().enumerate() {
            assert_eq!(index_of(n).map(usize::from), Some(i));
        }
        assert_eq!(index_of("blue"), None);
    }
}
