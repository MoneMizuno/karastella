//! Android 新版的設定頁（tablet-adaptation §2.1）：PC 的設定畫面嵌在主畫面裡
//! （`ui/settings_host.slint`）。Slint 的 Android 後端只有一個視窗，另開 `SettingsWindow` 會把主畫面換掉，
//! 所以這裡做一個和 `SettingsWindow` 同名、同方法的包裝，經 global `SettingsHost` 轉接；`settings_ui.rs` 照舊驅動
//! （`show`／`hide`＝蓋上／拿掉設定頁）。
//!
//! 另外放兩樣 Android 才有的接線：
//! - 草稿的即時套用：PC 由桌面歌詞每次問設定畫面（`effective`）；Android 的歌詞畫面每秒看設定檔，這裡交出「設定檔 ⊕ 草稿」
//!   （[`draft`]），改了馬上叫它重看（[`take_kick`]）。
//! - 選資料夾：PC 是系統的對話框（同步）；Android 叫出系統的選資料夾（SAF），選好之後才交回（[`pick_dir`]）。

use slint::{ComponentHandle, ModelRc, SharedString, StandardListViewItem};

use crate::{LyricsView, SRow, SettingsHost, SettingsText};

thread_local! {
    /// 主畫面（播放器接上時交來；設定頁嵌在它裡面）
    static MAIN: std::cell::RefCell<Option<slint::Weak<LyricsView>>> = const { std::cell::RefCell::new(None) };
    /// 草稿套上去之後的設定檔內容（設定頁開著、有草稿時）
    static DRAFT: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
    /// 草稿變了、歌詞畫面還沒照新的套用
    static KICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 等系統選資料夾的結果
    static PICKING: slint::Timer = slint::Timer::default();
}

/// 播放器接上時交主畫面（之後 [`SettingsWindow::new`] 才有東西可包）。
pub(crate) fn attach(ui: &LyricsView) {
    MAIN.with(|m| *m.borrow_mut() = Some(ui.as_weak()));
    crate::settings_dpad::connect(ui);
}

/// 設定頁開著時的「設定檔 ⊕ 草稿」（沒有草稿時 None：照設定檔）。
pub(crate) fn draft() -> Option<Vec<u8>> {
    DRAFT.with(|d| d.borrow().clone())
}

/// 交出新的草稿內容（`None`＝沒有草稿），並叫歌詞畫面馬上重看。
pub(crate) fn set_draft(bytes: Option<Vec<u8>>) {
    DRAFT.with(|d| *d.borrow_mut() = bytes);
    KICK.with(|k| k.set(true));
}

/// 歌詞畫面要不要馬上重看設定（拿走這個記號）。
pub(crate) fn take_kick() -> bool {
    KICK.with(std::cell::Cell::take)
}

/// 叫出系統的選資料夾，選好之後交回（`content://` 的網址；沒選、等太久不交回）。
/// 開著「所有檔案存取權」而且選的是內部共用空間時，換成真實的路徑（設定畫面的資料夾清單可以直接用）。
pub(crate) fn pick_dir(done: impl FnOnce(String) + 'static) {
    crate::intent::pick_lyrics_folder();
    let tries = std::cell::Cell::new(0u32);
    let done = std::cell::RefCell::new(Some(done));
    PICKING.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || {
                tries.set(tries.get() + 1);
                let got = crate::intent::take_lyrics_folder();
                let stop = got.is_some() || tries.get() > 2000;
                if let Some(uri) = got.filter(|t| !t.is_empty())
                    && let Some(f) = done.borrow_mut().take()
                {
                    f(real_path(&uri).unwrap_or(uri));
                }
                if stop {
                    PICKING.with(slint::Timer::stop);
                }
            },
        );
    });
}

/// 系統選資料夾給的網址 → 真實路徑（只認內部共用空間 `primary:`，而且要開著所有檔案存取權、真的讀得到）。
fn real_path(uri: &str) -> Option<String> {
    if crate::intent::all_files_access(false) != Some(true) {
        return None;
    }
    // 資料夾的網址是 …/tree/<id>，換成 …/document/<id> 就和選檔的網址同一套（intent::real_path）
    let rest = uri.strip_prefix("content://com.android.externalstorage.documents/tree/")?;
    let id = rest.split('/').next()?;
    let p = crate::intent::real_path(&format!(
        "content://com.android.externalstorage.documents/document/{id}"
    ))?;
    p.is_dir().then(|| p.display().to_string())
}

/// 和 `SettingsWindow` 同名的包裝：主畫面＋它的 global `SettingsHost`。
pub struct SettingsWindow(LyricsView);

// Slint 產生的元件沒有實作 Clone（不能 derive）：複製的是同一個畫面的另一個強參照
impl Clone for SettingsWindow {
    fn clone(&self) -> Self {
        SettingsWindow(slint::ComponentHandle::clone_strong(&self.0))
    }
}

/// [`SettingsWindow::as_weak`] 的結果。
#[derive(Clone)]
pub struct SettingsWeak(slint::Weak<LyricsView>);

impl SettingsWeak {
    pub fn upgrade(&self) -> Option<SettingsWindow> {
        self.0.upgrade().map(SettingsWindow)
    }
}

/// `window` 的替身：設定頁不是視窗，只回答開著沒有；關閉的要求不會來（返回鍵在 slint 那邊＝取消）。
// PC 的 settings_ui 用得到，Android 目前沒有呼叫的地方（和 PC 同一份介面，留著）
#[allow(dead_code)]
pub struct HostWindow<'a>(&'a SettingsWindow);

#[allow(dead_code)]
impl HostWindow<'_> {
    pub fn is_visible(&self) -> bool {
        self.0.h().get_shown()
    }
    pub fn on_close_requested(&self, _f: impl FnMut() -> slint::CloseRequestResponse + 'static) {}
}

macro_rules! prop {
    ($($get:ident, $set:ident: $t:ty;)*) => {$(
        pub fn $get(&self) -> $t { self.h().$get() }
        pub fn $set(&self, v: $t) { self.h().$set(v) }
    )*};
}

macro_rules! cb {
    ($($on:ident, $inv:ident ($($a:ident: $t:ty),*);)*) => {$(
        pub fn $on(&self, f: impl FnMut($($t),*) + 'static) { self.h().$on(f) }
        pub fn $inv(&self, $($a: $t),*) { self.h().$inv($($a),*) }
    )*};
}

#[allow(dead_code)]
impl SettingsWindow {
    /// 包住主畫面（播放器還沒接上時回錯誤）。
    pub fn new() -> Result<Self, slint::PlatformError> {
        MAIN.with(|m| m.borrow().as_ref().and_then(slint::Weak::upgrade))
            .map(SettingsWindow)
            .ok_or_else(|| slint::PlatformError::Other("主畫面還沒建好".into()))
    }
    fn h(&self) -> SettingsHost<'_> {
        self.0.global::<SettingsHost>()
    }
    pub fn as_weak(&self) -> SettingsWeak {
        SettingsWeak(self.0.as_weak())
    }
    pub fn window(&self) -> HostWindow<'_> {
        HostWindow(self)
    }
    pub fn global<'a, T: slint::Global<'a, LyricsView>>(&'a self) -> T {
        self.0.global::<T>()
    }
    /// 蓋上設定頁。
    pub fn show(&self) -> Result<(), slint::PlatformError> {
        self.h().set_shown(true);
        Ok(())
    }
    /// 拿掉設定頁（草稿交回由 settings_ui 的確定、取消處理；這裡清掉即時套用的那一份）。
    pub fn hide(&self) -> Result<(), slint::PlatformError> {
        self.h().set_shown(false);
        Ok(())
    }
    /// 清單一列的右鍵選單有哪些項目（有回傳值，`cb!` 寫不出來）。
    pub fn on_row_menu(&self, f: impl FnMut(i32, i32) -> crate::SMenus + 'static) {
        self.h().on_row_menu(f);
    }
    prop! {
        get_text, set_text: SettingsText;
        get_pages, set_pages: ModelRc<StandardListViewItem>;
        get_page, set_page: i32;
        get_rows, set_rows: ModelRc<SRow>;
        get_confirm, set_confirm: i32;
        get_font_field, set_font_field: i32;
        get_font_k, set_font_k: i32;
        get_font_n, set_font_n: i32;
        get_font_mine, set_font_mine: bool;
        get_font_choices, set_font_choices: ModelRc<StandardListViewItem>;
    }
    cb! {
        on_page_changed, invoke_page_changed(a: i32);
        on_enum_changed, invoke_enum_changed(a: i32, b: i32);
        on_bool_changed, invoke_bool_changed(a: i32, b: bool);
        on_int_changed, invoke_int_changed(a: i32, b: i32);
        on_text_changed, invoke_text_changed(a: i32, b: SharedString);
        on_reset_field, invoke_reset_field(a: i32);
        on_role_changed, invoke_role_changed(a: i32);
        on_toggle_open, invoke_toggle_open(a: i32);
        on_hotkey_pressed, invoke_hotkey_pressed(a: i32, b: SharedString, c: bool, d: bool, e: bool, f: bool);
        on_hotkey_cleared, invoke_hotkey_cleared(a: i32);
        on_folder_add, invoke_folder_add(a: i32);
        on_folder_recursive, invoke_folder_recursive(a: i32, b: i32, c: bool);
        on_folder_remove, invoke_folder_remove(a: i32, b: i32);
        on_folder_moved, invoke_folder_moved(a: i32, b: i32, c: i32);
        on_folder_open, invoke_folder_open(a: i32, b: i32);
        on_singer_add, invoke_singer_add(a: i32, b: SharedString);
        on_singer_color, invoke_singer_color(a: i32, b: i32, c: SharedString);
        on_singer_remove, invoke_singer_remove(a: i32, b: i32);
        on_order_toggled, invoke_order_toggled(a: i32, b: i32, c: bool);
        on_order_moved, invoke_order_moved(a: i32, b: i32, c: i32);
        on_clear_records, invoke_clear_records(a: i32);
        on_override_reset, invoke_override_reset(a: i32, b: i32);
        on_row_command, invoke_row_command(a: i32, b: i32, c: SharedString);
        on_skin_import, invoke_skin_import(a: i32);
        on_font_added, invoke_font_added(a: i32, b: SharedString);
        on_font_removed, invoke_font_removed(a: i32, b: i32);
        on_font_changed, invoke_font_changed(a: i32, b: i32, c: SharedString);
        on_font_moved, invoke_font_moved(a: i32, b: i32, c: i32);
        on_font_reset, invoke_font_reset(a: i32);
        on_font_filter, invoke_font_filter(a: SharedString);
        on_font_manage, invoke_font_manage();
        on_compact_changed, invoke_compact_changed(a: bool);
        on_edit_begin, invoke_edit_begin(a: i32, b: i32);
        on_edit_undo, invoke_edit_undo();
        on_edit_done, invoke_edit_done();
        on_ok, invoke_ok();
        on_cancel, invoke_cancel();
    }
}

// ── Android 的頁與列在 settings_rows_android.rs（桌面的單元測試也編） ──

use karastella_core::settings::Value;

/// 「工作資料夾：」那一行：設了照設定，沒設是 App 資料夾（內部共用空間的前綴拿掉）。
pub(super) fn workdir_text(
    dir: &std::path::Path,
    layer: &karastella_core::settings::Layer,
) -> String {
    let short = |p: &str| {
        p.strip_prefix("/storage/emulated/0/")
            .unwrap_or(p)
            .to_string()
    };
    match super::lookup(layer, crate::tablet_settings::WORKDIR) {
        Some(Value::Str(w)) if !w.is_empty() => short(&w),
        _ => crate::tf(
            "LyricsSettings",
            "App 資料夾（{0}）",
            &[&short(&dir.display().to_string())],
        ),
    }
}

/// 資料夾清單後面接系統授權的歌詞資料夾（`[overlay] android_lyrics_tree`）。
pub(super) fn with_trees(
    mut rows: Vec<crate::SFolder>,
    layer: &karastella_core::settings::Layer,
) -> Vec<crate::SFolder> {
    for r in &mut rows {
        if let Some(x) = r.path.strip_prefix("/storage/emulated/0/") {
            r.path = x.into();
        }
    }
    rows.extend(crate::tablet_settings::lyrics_trees(layer).iter().map(|u| {
        crate::SFolder {
            path: crate::tf(
                "LyricsSettings",
                "{0}（系統授權）",
                &[&crate::tablet_settings::tree_label(u)],
            )
            .into(),
            recursive: true,
        }
    }));
    rows
}

/// 匯入樣式包選到的是系統授權的網址（讀不了資料夾）時的說明。
pub(super) fn skin_needs_all_files() -> SharedString {
    crate::tc(
        "LyricsSettings",
        "",
        "如需匯入樣式包，請先在「歌詞探索」頁開啟「直接讀音樂與歌詞（所有檔案存取權）」。",
    )
    .into()
}

impl super::State {
    /// 系統授權的歌詞資料夾的改動（新增 `content://`、移除排在一般資料夾後面的那幾列）；不是的話 None（照一般資料夾）。
    /// 進草稿（取消時還原）；按「確定」後由播放器那邊同步（player_ui）。
    pub(super) fn tree_edit(&mut self, op: &super::FolderOp, plain: usize) -> Option<bool> {
        let mut trees = crate::tablet_settings::lyrics_trees(&self.layer());
        match op {
            super::FolderOp::Add(p) if p.starts_with("content://") => {
                if trees.contains(p) {
                    return Some(false);
                }
                trees.push(p.clone());
            }
            super::FolderOp::Remove(k) if *k >= plain => {
                if k - plain >= trees.len() {
                    return Some(false);
                }
                trees.remove(k - plain);
            }
            super::FolderOp::Recursive(k, _) if *k >= plain => return Some(false),
            _ => return None,
        }
        self.put(
            crate::tablet_settings::LYRICS_TREE,
            Some(Value::List(trees.into_iter().map(Value::Str).collect())),
        );
        Some(true)
    }
}
