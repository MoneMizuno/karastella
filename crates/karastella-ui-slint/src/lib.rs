//! Karastella 的 Slint 畫面：桌面歌詞的逐字掃光。
//!
//! - 顯示時間軸用核心的 [`karastella_core::display::Display`]（[`LyricsTimeline`] 把它接成 [`karastella_view::present::Timeline`]）。
//! - 對時與換頁用 [`karastella_view`]（和介面框架無關）；這裡只有 Slint 的畫面與 [`SlintHost`]（渲染端）。
//! - 時間：每一格畫面向 Rust 取「現在的歌詞時間」（`lyric-time`，時鐘由 Rust 擁有，tech-stack §2）；掃光不自己算時間。
//! - 換頁：每一格之後（`frame`）檢查排在後面的那一頁到了沒；到了就換上，並通知 Presenter 補再下一頁。

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use karastella_core::display::{Display, Scene};
use karastella_core::fontrun::Font;
use karastella_view::fonts::FontTable;
use karastella_view::look::{Align, Look};
use karastella_view::present::{Host, Timeline};

/// Android 的 `thread_local!` 換成共用一個位子的（一個行程最多 128 個）。巨集要給後面的模組用，排在最前面
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[macro_use]
mod local;

/// 印一行訊息：桌面印到標準輸出；Android 的標準輸出沒有人看，寫進系統的記錄（logcat，標籤 `Kotonoha`）。
#[macro_export]
macro_rules! say {
    ($($t:tt)*) => { $crate::say_line(&format!($($t)*)) };
}

/// [`say!`] 的本體。
pub fn say_line(s: &str) {
    #[cfg(not(target_os = "android"))]
    println!("{s}");
    #[cfg(target_os = "android")]
    android::log_write(s);
}

/// Android 專用的接線（入口、系統記錄與語言、示範的觸控與選檔；從這裡與 demo.rs 搬出去）
#[cfg(target_os = "android")]
mod android;
/// Android 的浮動歌詞：`:overlay` 行程的繪製與跟歌
#[cfg(target_os = "android")]
mod android_overlay;
// 藍圖出圖、Studio、桌面歌詞的殼（控制面板、第一次啟動）：Rust 版只在 Windows 編（Android 的 android-studio 另外帶 Studio）；
// Linux、macOS 只編跨平台的部分（顯示、播放、打點），Qt 版是正式版
#[cfg(all(windows, feature = "blueprint"))]
pub mod blueprint;
#[cfg(all(windows, feature = "blueprint"))]
pub mod blueprint_android;
pub mod calibration;
pub mod codes;
pub mod demo;
pub mod ext;
/// 平常啟動時的程式設定資料夾（Studio 與桌面歌詞共用）
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
mod home;
/// player-bridge 的服務：Windows（具名管道）與 Android（Unix socket，浮動歌詞）
#[cfg(any(windows, target_os = "android"))]
pub mod hubsvc;
#[cfg(target_os = "android")]
mod intent;
/// 記錄檔：桌面歌詞（Windows）與 Android 的浮動歌詞
#[cfg(any(windows, target_os = "android"))]
mod logs;
#[cfg(windows)]
mod panel;
/// 播放器的邏輯層（PC 與平板共用，不分平台）
pub mod player;
pub mod player_focus;
/// 選歌「你加入的資料夾」（android-flows §4.1）
#[cfg(feature = "app-next")]
mod player_folders;
/// 播放器畫面的接線（新版 app-next；ui/player.slint）
#[cfg(feature = "app-next")]
mod player_ui;
/// 設定頁的遙控器與方向鍵（ui/settings_host.slint；桌面只有測試用）
#[cfg(any(target_os = "android", feature = "app-next"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod settings_dpad;
// 播放器的「資訊」分頁（design/player §5.5 E）：標籤與格式參數 → 資訊列
#[cfg_attr(not(feature = "app-next"), allow(dead_code))]
mod player_info;
// 選歌搜尋的比對規則（design/player §5.10）：播放器的搜尋（player_find）用
#[cfg_attr(not(feature = "app-next"), allow(dead_code))]
mod player_search;

/// 目前這首的歌詞有沒有標演唱者（singer-display §4 S-1；建顯示時間軸時記下；0＝還不知道、1＝有、2＝沒有）。
/// 設定頁的演唱者那一組在「沒有」時多一句提示。
static SINGERS_MARKED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub(crate) fn note_singers_marked(on: bool) {
    SINGERS_MARKED.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
}

#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn singers_unmarked() -> bool {
    SINGERS_MARKED.load(std::sync::atomic::Ordering::Relaxed) == 2
}
/// 目前這首的翻譯軌（語言, 軌名）：設定的「翻譯軌」列得出來。
type TranslationTracks = Vec<(Option<String>, Option<String>)>;
static TRANSLATION_TRACKS: std::sync::Mutex<TranslationTracks> = std::sync::Mutex::new(Vec::new());

pub(crate) fn note_translation_tracks(doc: &karastella_core::ir::Document) {
    if let Ok(mut v) = TRANSLATION_TRACKS.lock() {
        *v = doc
            .tracks
            .iter()
            .filter(|t| t.role == karastella_core::ir::TrackRole::Translation)
            .map(|t| (t.lang.clone(), t.name.clone()))
            .collect();
    }
}

#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn translation_tracks() -> TranslationTracks {
    TRANSLATION_TRACKS
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default()
}
// 選歌的「媒體庫」路線（design/player §5.3 C2）：媒體庫的歌 → 分類、往下一層、搜尋
#[cfg_attr(not(feature = "app-next"), allow(dead_code))]
mod library;
/// 桌面歌詞互動模式的時間微調（電腦版與 Android 的浮動歌詞共用）
pub mod nudge;
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(all(target_os = "android", kt_studio)), allow(dead_code))]
mod other_song;
/// Android 浮動歌詞互動模式的說明（觸控；出圖也用，翻譯情境 TapTablet）。
pub const TOUCH_HINT: &str = "拖曳左右把手調整寬度・拖曳中央移動・雙指縮放調整字級・點兩下恢復穿透";
#[cfg(windows)]
pub mod players;
/// 快速打點的手把輸入（PC 與平板共用，不分平台）
pub mod quick_tap;
/// 桌面歌詞的設定畫面（Android 新版也用同一份，嵌在主畫面裡：tablet-adaptation §2.1）
#[cfg(any(windows, all(target_os = "android", feature = "app-next")))]
mod settings_ui;
/// 桌面歌詞卡頓的除錯紀錄（環境變數 KARASTELLA_SYNC_TRACE）
#[cfg(windows)]
mod synctrace;
/// Studio「編輯獨立外觀…」用同一個設定視窗
#[cfg(kt_studio)]
pub use settings_ui::SettingsUi;
/// 深淺色（Studio 與桌面歌詞的設定、控制面板共用 `[general] appearance`）
#[cfg(any(kt_studio_ui, windows))]
pub mod look;
/// 平台外殼（剪貼簿、開資料夾、不用回答的訊息框；design/tablet-adaptation §9 A-2）
pub mod shell;
/// 把畫面畫成圖（`cargo xtask ui-shots`）。藍圖樣稿與出圖只在 `blueprint` 功能時編
#[cfg(all(windows, feature = "blueprint"))]
pub mod shots;
pub mod song;
/// 一首歌的歌詞：找、讀、建顯示時間軸（PC 的桌面歌詞與 Android 的浮動歌詞共用）
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub mod songlyrics;
/// 走訪過的資料夾記在設定資料夾，下次開程式不必整個重讀（docs/spec/folder-scan.md §4）；程式啟動時叫一次。
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn remember_folders(config: &std::path::Path) {
    #[cfg(windows)]
    karastella_core::scan::set_stamp_of(|dir| {
        karastella_shell::volume::stamp(dir)
            .map(|(changed_ns, id)| karastella_core::scan::Stamp { changed_ns, id })
    });
    #[cfg(target_os = "android")]
    intent::watch_folders(config);
    karastella_core::scan::remember_in(config);
}
/// 備份與還原（docs/design/backup-restore.md）
#[cfg(all(target_os = "android", kt_studio_ui))]
mod backup_ui;
/// 桌面歌詞設定畫面開著時的示範文字
#[cfg_attr(not(windows), allow(dead_code))]
mod demo_scene;
/// 在背景做、畫面最多等 0.1 秒
#[cfg_attr(not(kt_studio), allow(dead_code))]
mod later;
#[cfg(kt_studio)]
mod live_layer;
/// 歌詞資料夾的索引（同一個行程共用一份、在背景建）
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
mod lyric_index;
/// 正在還原備份：一次一個，期間播放器不寫紀錄
#[cfg(feature = "app-next")]
#[cfg_attr(not(all(target_os = "android", kt_studio_ui)), allow(dead_code))]
mod restoring;
/// 共用空間的歌詞資料夾：專案改名以前的名稱在背景改成新的（Android）
#[cfg(any(test, target_os = "android"))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod shared_lyrics;
#[cfg(kt_studio)]
pub mod studio_align;
#[cfg(kt_studio)]
pub mod studio_app;
pub mod studio_audio;
#[cfg(kt_studio)]
pub mod studio_autofill;
#[cfg(kt_studio)]
pub mod studio_autoread;
#[cfg(kt_studio)]
pub mod studio_autosave;
#[cfg(kt_studio)]
pub mod studio_batch;
#[cfg(kt_studio)]
pub mod studio_context;
#[cfg(kt_studio)]
pub mod studio_export;
#[cfg(kt_studio)]
pub mod studio_find;
#[cfg(kt_studio)]
pub mod studio_gamepad;
#[cfg(kt_studio)]
pub mod studio_help;
/// 復原步驟的名稱
#[cfg(kt_studio)]
pub mod studio_history;
#[cfg(kt_studio)]
pub mod studio_impact;
#[cfg(kt_studio)]
pub mod studio_interlude;
#[cfg(kt_studio)]
pub mod studio_lineops;
#[cfg(kt_studio)]
pub mod studio_links;
#[cfg(kt_studio)]
pub mod studio_menus;
#[cfg(kt_studio)]
pub mod studio_meta;
#[cfg(kt_studio)]
pub mod studio_multisel;
#[cfg(kt_studio)]
pub mod studio_options;
#[cfg(kt_studio)]
pub mod studio_output;
#[cfg(kt_studio)]
pub mod studio_plugins;
#[cfg(kt_studio)]
pub mod studio_preview;
#[cfg(kt_studio)]
pub mod studio_profiles;
/// 右欄的「屬性」分頁
#[cfg(kt_studio)]
pub mod studio_props;
#[cfg(kt_studio)]
pub mod studio_quick;
#[cfg(kt_studio)]
pub mod studio_reading;
#[cfg(kt_studio)]
pub mod studio_readingpanel;
#[cfg(kt_studio)]
pub mod studio_readingtable;
#[cfg(kt_studio)]
pub mod studio_recent;
#[cfg(kt_studio)]
pub mod studio_recog;
#[cfg(kt_studio)]
pub mod studio_recog_results;
#[cfg(kt_studio)]
pub mod studio_recovery;
#[cfg(kt_studio)]
pub mod studio_reopen;
#[cfg(kt_studio)]
pub mod studio_roles;
#[cfg(kt_studio)]
pub mod studio_seg;
#[cfg(kt_studio)]
pub mod studio_shortcuts;
#[cfg(kt_studio)]
pub mod studio_singers;
#[cfg(kt_studio)]
pub mod studio_source;
#[cfg(kt_studio)]
pub mod studio_spaces;
#[cfg(kt_studio)]
pub mod studio_speed;
#[cfg(kt_studio)]
pub mod studio_split;
#[cfg(kt_studio)]
pub mod studio_staking;
#[cfg(kt_studio)]
pub mod studio_statusbar;
#[cfg(kt_studio)]
pub mod studio_syntax;
pub mod studio_table;
#[cfg(kt_studio)]
pub mod studio_tap;
#[cfg(kt_studio)]
pub mod studio_textpanel;
#[cfg(kt_studio)]
pub mod studio_tidy;
#[cfg(kt_studio)]
pub mod studio_timeclip;
#[cfg(kt_studio)]
pub mod studio_timeline;
#[cfg(kt_studio)]
pub mod studio_tracks;
#[cfg(kt_studio)]
pub mod studio_transform;
#[cfg(kt_studio)]
pub mod studio_translation;
#[cfg(kt_studio)]
pub mod studio_validation;
#[cfg(kt_studio)]
pub mod studio_workspace;
/// 歌詞表、文字面板、翻譯面板的文字大小
#[cfg(kt_studio)]
pub mod studio_zoom;
mod tap_screen;
pub mod tapping;
pub mod text_menu;
pub mod touch_down;
pub mod undo_step;
/// Android 的單一視窗上疊 Studio 與對話框（design/tablet-adaptation §9 A-3）
pub mod window_stack;
// 平板的設定頁：Slint 接線那段只在 Android；單元測試在桌面也跑。桌面也編（出圖畫 Android 設定頁用，
// 只用到照設定排出各列的部分），桌面用不到的部分不算未使用
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
mod tablet_settings;
// 網址裡的 %XX（Android 的文件網址）
/// 別的 App 交來的檔放在 `opened/` 的哪裡（只有 Android 用；規則各平台都測）
mod opened;
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
mod uri;
// 螢幕常亮（design/player §5.1、§5.7 A：浮動歌詞開著時）：判斷在這裡，Android 的浮動歌詞行程每半秒問一次
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod keep_awake;
// 音訊焦點與裝置變化的處置（design/player §5.8）：判斷在這裡，Android 的播放控制照它做
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod media_focus;
// Android 主 App 的 player-bridge 用戶端（主 App 自己播的歌當播放器外掛，送給浮動歌詞行程）：
// 和 Linux 的播放器資訊共用一份（karastella-shell）
#[cfg(target_os = "android")]
mod bridge_client {
    pub(crate) use karastella_shell::bridge_client::{Link, Reporter, Snapshot};
    /// 別的音樂 App 的歌（系統的媒體工作階段）。
    pub(crate) const PLAYER_MEDIA: &str = "android-media";
}
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod welcome;

/// 拿掉另外寫在最前面的字母：「&3  1.0×」→「1.0×」、「&J  First Line」→「First Line」（字裡找不到不重複的字母時的寫法）。
pub(crate) fn drop_lead(s: &str) -> &str {
    let mut it = s.char_indices();
    match (it.next(), it.next(), it.next(), it.next()) {
        (Some((_, '&')), Some((_, c)), Some((_, ' ')), Some((i, ' '))) if c != '&' => &s[i + 1..],
        _ => s,
    }
}

/// 標籤拿掉助記符（第一步整個拿掉「(&X)」；按得到的欄位改由 `settings_ui::split_mnemonic` 畫出字母，PV-443）。
pub(crate) fn plain(s: &str) -> String {
    let s = drop_lead(s);
    let mut out = String::with_capacity(s.len());
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        // 「(&X)」或「(X)」（X 是一個英數字）
        if cs[i] == '(' {
            let j = if cs.get(i + 1) == Some(&'&') {
                i + 2
            } else {
                i + 1
            };
            if cs.get(j).is_some_and(char::is_ascii_alphanumeric) && cs.get(j + 1) == Some(&')') {
                i = j + 2;
                continue;
            }
        }
        if cs[i] != '&' {
            out.push(cs[i]);
        }
        i += 1;
    }
    out
}

/// 單一執行個體與收另一個程式送來的要求
#[cfg(windows)]
pub mod single;

/// 工作目錄能不能用的檢查與說明（各平台共用）
pub mod workdir_check;

/// 字型管理庫的執行端：掃描、載入、同名用哪一份（桌面與 Android 共用）
pub mod fontlibrary;
/// 字型管理庫的對話框（Android：有 Studio 的建置才有疊對話框的畫面）
#[cfg(any(windows, all(target_os = "android", kt_studio_ui)))]
pub mod fontlibrary_dialog;

/// 「關於」的內文與桌面歌詞的關於視窗（Studio 與桌面歌詞共用）
pub mod about;
/// 授權與第三方聲明、隱私說明（Studio 與桌面歌詞共用）
pub mod notices;

// 畫面在 ui/lyrics.slint；翻譯的字串表（Tr）由 build.rs 產生，連同翻譯一起編進來
// slint-build 產生的程式碼有 todo! 之類，本專案的 lint 擋這些：只對產生的那一段放行（原本 slint! 巨集展開的碼 clippy 不看）
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::todo,
    clippy::unwrap_used,
    unused
)]
mod generated {
    slint::include_modules!();

    /// 產生的視窗元件都能疊在 Android 的單一視窗上（`window_stack`）：Slint 為每個元件產生了
    /// 「元件 → 元件樹」的轉換，拿一份強參照轉過去。
    macro_rules! hosted {
        ($t:ident) => {
            impl crate::window_stack::Hosted for $t {
                const MAIN: bool = true;
                fn set_blocked(&self, on: bool) {
                    $t::set_blocked(self, on);
                }
                fn on_blocked_press(&self, f: Box<dyn Fn()>) {
                    $t::on_blocked_press(self, f);
                }
                fn item_tree(&self) -> slint::private_unstable_api::re_exports::ItemTreeRc {
                    use slint::private_unstable_api::re_exports::{ItemTreeVTable, VRc};
                    let rc: VRc<ItemTreeVTable, _> =
                        slint::ComponentHandle::clone_strong(self).into();
                    VRc::into_dyn(rc)
                }
                fn touch_sizes(&self) {
                    slint::ComponentHandle::global::<crate::Kit>(self).set_touch(true);
                }
                fn on_typing(&self, f: Box<dyn Fn(bool)>) {
                    self.on_typing_changed(move |on| f(on));
                }
                fn on_lift_for(&self, f: fn(f32, f32) -> f32) {
                    slint::ComponentHandle::global::<crate::KStack>(self).on_lift_for(f);
                }
                fn wire_text(&self) {
                    crate::text_menu::wire(self, crate::window_stack::weak_tree(self));
                }
            }
        };
        ($t:ident; $blocks:literal) => {
            impl crate::window_stack::Hosted for $t {
                const BLOCKS: bool = $blocks;
                fn set_blocked(&self, on: bool) {
                    slint::ComponentHandle::global::<crate::KStack>(self).set_blocked(on);
                }
                fn on_blocked_press(&self, f: Box<dyn Fn()>) {
                    slint::ComponentHandle::global::<crate::KStack>(self).on_blocked_press(f);
                }
                fn item_tree(&self) -> slint::private_unstable_api::re_exports::ItemTreeRc {
                    use slint::private_unstable_api::re_exports::{ItemTreeVTable, VRc};
                    let rc: VRc<ItemTreeVTable, _> =
                        slint::ComponentHandle::clone_strong(self).into();
                    VRc::into_dyn(rc)
                }
                fn touch_sizes(&self) {
                    slint::ComponentHandle::global::<crate::Kit>(self).set_touch(true);
                }
                fn stack_layer(&self, layer: Option<crate::window_stack::Layer>) {
                    let g = slint::ComponentHandle::global::<crate::KStack>(self);
                    g.set_single(true);
                    match layer {
                        Some(l) => {
                            g.set_backdrop(l.backdrop);
                            g.set_width(l.width);
                            g.set_height(l.height);
                            g.set_pan(0.0);
                            g.set_stacked(true);
                        }
                        None => g.set_stacked(false),
                    }
                }
                fn need(&self) -> (f32, f32) {
                    let g = slint::ComponentHandle::global::<crate::KStack>(self);
                    let (w, h) = (g.get_need_width(), g.get_need_height());
                    if g.get_stacked() {
                        // 四周各留 16，上面一條標題列（KDialog）
                        let row = slint::ComponentHandle::global::<crate::Kit>(self).get_row();
                        (w + 32.0, h + 32.0 + row)
                    } else {
                        (w, h)
                    }
                }
                fn on_stack_close(&self, f: Box<dyn Fn()>) {
                    slint::ComponentHandle::global::<crate::KStack>(self).on_close(f);
                }
                fn on_typing(&self, f: Box<dyn Fn(bool)>) {
                    slint::ComponentHandle::global::<crate::KStack>(self)
                        .on_typing(move |on| f(on));
                }
                fn on_lift_for(&self, f: fn(f32, f32) -> f32) {
                    slint::ComponentHandle::global::<crate::KStack>(self).on_lift_for(f);
                }
                fn wire_text(&self) {
                    crate::text_menu::wire(self, crate::window_stack::weak_tree(self));
                }
                fn on_step(&self, k: crate::window_stack::Keys) {
                    let g = slint::ComponentHandle::global::<crate::KStack>(self);
                    g.on_step(k.step);
                    g.on_text_key(move |t, shift, command, repeat| {
                        (k.text_key)(
                            &t,
                            crate::window_stack::KeyMods {
                                shift,
                                command,
                                repeat,
                            },
                        )
                    });
                    g.on_on_combo(k.on_combo);
                    g.on_ok_key(k.ok_key);
                    g.on_pan_for(k.pan);
                    g.on_layer_focused(k.layer_focused);
                }
            }
        };
    }
    /// 繼承 KDialog 的對話框：疊上來時置中、截圖當底、標題列的 ✕（window_stack）；PC 開著時先開的視窗不能操作。
    macro_rules! hosted_dialog {
        ($($t:ident),* $(,)?) => {$(
            hosted!($t; true);
        )*};
    }
    /// 同上，但 PC 開著時別的視窗照樣能操作（不改目前專案的資料、或本來就要一邊看一邊編：design/dialogs §1）。
    macro_rules! hosted_free {
        ($($t:ident),* $(,)?) => {$(
            hosted!($t; false);
        )*};
    }
    #[cfg(kt_studio_ui)]
    hosted!(StudioWindow);
    #[cfg(kt_studio_ui)]
    hosted_dialog!(
        StudioCalibrationDialog,
        StudioCrossReadingDialog,
        StudioPasteTimesDialog,
        StudioPasteNoMatch,
        StudioExportDialog,
        StudioGotoDialog,
        StudioImpactDialog,
        StudioKanaLineDialog,
        StudioMetaDialog,
        StudioOffsetDialog,
        StudioOptionsDialog,
        StudioPluginsDialog,
        StudioProfilesDialog,
        StudioRecogDialog,
        StudioRolesDialog,
        StudioRecoveryDialog,
        StudioReopenDialog,
        StudioRubyDialog,
        StudioShortcutsDialog,
        StudioSingersDialog,
        StudioSingerEditDialog,
        StudioSourceAsk,
        StudioSpeedDialog,
        StudioLinksDialog,
        StudioMessage,
        StudioAutofillIntro,
        StudioBackupDialog,
        StudioStartCard,
        StudioReadingTableDialog,
        StudioReadingPairDialog,
        StudioSplitDialog,
        StudioPairDialog,
        StudioTrackDeleteDialog,
        StudioTrackDialog,
        StudioTransformDialog,
        StudioWorkspaceManage,
        StudioNameDialog,
        FontLibraryDialog,
    );
    #[cfg(kt_studio_ui)]
    hosted_free!(
        StudioAlignDialog,
        StudioBatchDialog,
        StudioFindDialog,
        StudioHelpWindow,
        StudioLicensesWindow,
        StudioAboutWindow,
        SettingsWindow,
        StudioTextPanel,
        StudioValidationPanel,
    );
}
pub use generated::*;

mod tr_keys;
pub use tr_keys::TR_KEYS;
mod tr_extra;
pub use tr_extra::TR_EXTRA;
mod tr_android;
pub use tr_android::TR_ANDROID;

/// 翻一句：情境、區分註記、繁中原文照 Qt 版 `translate`；不在 [`TR_KEYS`] 裡的照原文。
/// 要有一個畫面（Slint 的字串表掛在元件上），語言照 [`select_language`]。
pub fn tr(ui: &LyricsView, ctx: &str, comment: &str, src: &str) -> String {
    let s = match tr_index(ctx, comment, src) {
        Some(i) => ui.global::<Tr>().invoke_get(i as i32).to_string(),
        None => src.to_string(),
    };
    // 產品名稱的佔位 `{app}`（核心 `brand`）
    karastella_core::brand::substitute(&s).into_owned()
}

/// 查不到譯文的句子（情境｜註記｜原文）：畫面上不管哪種語言都是原文。出圖時每個對話框都會打開，最後一起列出來。
#[cfg(feature = "blueprint")]
pub static TR_MISSING: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// 同 [`tr_find`]；查不到的記下來（只在出圖的建置）。
fn tr_index(ctx: &str, comment: &str, src: &str) -> Option<usize> {
    let i = tr_find(ctx, comment, src);
    // 語言名稱（情境 Native）本來就照那個語言寫，不翻
    #[cfg(feature = "blueprint")]
    if i.is_none()
        && ctx != "Native"
        && src.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c))
        && let Ok(mut m) = TR_MISSING.lock()
    {
        m.insert(format!("{ctx}｜{comment}｜{src}"));
    }
    i
}

/// 這一句在字串表的位置（TR_KEYS，再來是 TR_EXTRA、TR_ANDROID）；不在表裡回 None。
fn tr_find(ctx: &str, comment: &str, src: &str) -> Option<usize> {
    TR_KEYS
        .iter()
        .position(|k| k.0 == ctx && k.1 == comment && k.2 == src)
        .or_else(|| {
            // Rust 版專用的字串（src/tr_extra.rs，再來是 src/tr_android.rs）：排在 TR_KEYS 後面
            comment
                .is_empty()
                .then(|| {
                    TR_EXTRA
                        .iter()
                        .chain(TR_ANDROID)
                        .position(|k| k.0 == ctx && k.1 == src)
                })
                .flatten()
                .map(|j| TR_KEYS.len() + j)
        })
        .or_else(|| {
            // 選單的字（Menu 情境、註記＝指令 ID）：排在最後（build.rs）
            (ctx == "Menu")
                .then(|| MENU_KEYS.iter().position(|k| k.0 == comment && k.1 == src))
                .flatten()
                .map(|j| TR_KEYS.len() + TR_EXTRA.len() + TR_ANDROID.len() + j)
        })
}

// 選單列的指令（build.rs 產生）：（指令 ID, 繁中原文）
include!(concat!(env!("OUT_DIR"), "/menu_keys.rs"));

/// 程式自己出錯時的訊息：`started`＝已經起來了（即將結束），否則是起不來。那時畫面可能還沒建好、字串表查不到，
/// 所以四種語言直接寫在這裡。
#[must_use]
pub fn fatal_text(started: bool, detail: &str) -> String {
    let head = match (started, codes::language()) {
        (true, "ja") => "予期しないエラーが発生したため、プログラムを終了します。",
        (true, "en") => "An unexpected error occurred. The program will now close.",
        (true, "ko") => "예기치 않은 오류가 발생하여 프로그램을 종료합니다.",
        (true, _) => "發生未預期的錯誤，程式即將結束。",
        (false, "ja") => "プログラムを起動できませんでした。",
        (false, "en") => "The program could not start.",
        (false, "ko") => "프로그램을 시작할 수 없습니다.",
        (false, _) => "無法啟動程式。",
    };
    format!("{head}\n\n{detail}")
}

/// 翻一句再填參數（原文裡的 `{0}`、`{1}`…照順序換成 `args`；沒有區分註記）。
pub fn tf(ctx: &str, src: &str, args: &[&str]) -> String {
    let names: Vec<String> = (0..args.len()).map(|i| i.to_string()).collect();
    let values: Vec<(&str, String)> = names
        .iter()
        .zip(args)
        .map(|(n, a)| (n.as_str(), (*a).to_string()))
        .collect();
    codes::fill(&tc(ctx, "", src), &values)
}

thread_local! {
    /// 翻譯用的字串表（[`use_for_tr`]／[`use_for_tr_studio`] 登記；字串表掛在元件上，畫面不在了就回 None）。
    static TR_GET: std::cell::RefCell<Option<TrGet>> = const { std::cell::RefCell::new(None) };
}

/// （索引, 是不是要單數形）→ 譯文。
type TrGet = Box<dyn Fn(i32, bool) -> Option<String>>;

/// 登記翻譯用的畫面：之後 [`tc`] 不必再傳畫面（同一個執行緒）。
pub fn use_for_tr(ui: &LyricsView) {
    TR_COPY.with(|c| *c.borrow_mut() = None);
    let w = ui.as_weak();
    TR_GET.with(|t| {
        *t.borrow_mut() = Some(Box::new(move |i, one| {
            w.upgrade().map(|u| {
                let g = u.global::<Tr>();
                if one {
                    g.invoke_get_one(i)
                } else {
                    g.invoke_get(i)
                }
                .to_string()
            })
        }));
    });
}

/// 右鍵選單的文字：助記符「(&A)」→「(A)」、其他的「&」拿掉（「&&」是一個 &）。Slint 自己畫的選單不認「&」。
/// Android 沒有 Alt 可按，「(&A)」整個拿掉（和選單列一樣）。
#[must_use]
pub fn menu_label(s: &str) -> String {
    let s = if cfg!(target_os = "android") {
        drop_lead(s)
    } else {
        s
    };
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cfg!(target_os = "android") && matches!(cs[i..], ['(', '&', _, ')', ..]) {
            i += 4;
            continue;
        }
        if cs[i] == '&' {
            if cs.get(i + 1) == Some(&'&') {
                out.push('&');
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        out.push(cs[i]);
        i += 1;
    }
    out
}

/// 同 [`use_for_tr`]，給 Studio 的主視窗。
#[cfg(kt_studio_ui)]
pub fn use_for_tr_studio(ui: &StudioWindow) {
    TR_COPY.with(|c| *c.borrow_mut() = None);
    let w = ui.as_weak();
    TR_GET.with(|t| {
        *t.borrow_mut() = Some(Box::new(move |i, one| {
            w.upgrade().map(|u| {
                let g = u.global::<Tr>();
                if one {
                    g.invoke_get_one(i)
                } else {
                    g.invoke_get(i)
                }
                .to_string()
            })
        }));
    });
}

/// 一張譯文表（索引同字串鍵；沒有譯文的是 `None`）
type TrTable = Vec<Option<String>>;

/// 目前語言的譯文整份：給背景執行緒用（字串表掛在畫面上，只有畫面執行緒拿得到）。
#[derive(Clone)]
pub struct TrSnapshot(std::sync::Arc<(TrTable, TrTable)>);

thread_local! {
    /// 這種語言取過的那一份（換畫面、換語言時清掉）：每次開背景工作都要用，整份重取要好幾毫秒
    static TR_COPY: std::cell::RefCell<Option<TrSnapshot>> = const { std::cell::RefCell::new(None) };
}

/// 在畫面執行緒取一份（換語言之後會重取）。
#[must_use]
pub fn tr_snapshot() -> TrSnapshot {
    if let Some(s) = TR_COPY.with(|c| c.borrow().clone()) {
        return s;
    }
    let s = read_tr();
    TR_COPY.with(|c| *c.borrow_mut() = Some(s.clone()));
    s
}

fn read_tr() -> TrSnapshot {
    let all = TR_KEYS.len() + TR_EXTRA.len() + TR_ANDROID.len();
    let ones = TR_KEYS.iter().filter(|k| k.2.contains("%n")).count();
    TR_GET.with(|t| {
        let t = t.borrow();
        let get = |n: usize, one: bool| {
            (0..n)
                .map(|i| t.as_ref().and_then(|g| g(i as i32, one)))
                .collect()
        };
        TrSnapshot(std::sync::Arc::new((get(all, false), get(ones, true))))
    })
}

/// 這個執行緒之後的 [`tc`]、[`tn`] 照這份譯文。
pub fn use_tr_snapshot(s: TrSnapshot) {
    TR_GET.with(|t| {
        *t.borrow_mut() = Some(Box::new(move |i, one| {
            let list = if one { &s.0.1 } else { &s.0.0 };
            list.get(usize::try_from(i).ok()?)?.clone()
        }));
    });
}

/// 翻一句（用登記的畫面；還沒登記時照原文）。選單路徑的「▸」一律換成「›」（[`glyph_safe`]）。
pub fn tc(ctx: &str, comment: &str, src: &str) -> String {
    let Some(i) = tr_index(ctx, comment, src) else {
        return glyph_safe(src);
    };
    TR_GET.with(|t| {
        glyph_safe(
            &t.borrow()
                .as_ref()
                .and_then(|get| get(i as i32, false))
                .unwrap_or_else(|| src.to_string()),
        )
    })
}

/// 一組情境裡有區分註記的字全部照目前的介面語言翻好：（區分註記, 譯文）。給取不到字串表的執行緒用
/// （字串表掛在畫面上、只能在畫面的執行緒取；例：系統匣的執行緒，`tray.rs`）。要在畫面的執行緒呼叫。
#[must_use]
pub fn tr_context(ctx: &str) -> Vec<(String, String)> {
    TR_KEYS
        .iter()
        .filter(|k| k.0 == ctx && !k.1.is_empty())
        .map(|k| (k.1.to_string(), tc(ctx, k.1, k.2)))
        .collect()
}

/// 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸，畫成空白（桌面歌詞設定先改；
/// 慣用輸出設定的藍圖看到 Studio 也一樣，「檔案 ▸ 工作目錄 ▸ 變更…」這類句子統一在這裡換）。
/// 翻好的句子都從這裡出去，產品名稱的佔位 `{app}` 也在這裡代入（核心 `brand`；docs/design/branding.md）。
#[must_use]
pub fn glyph_safe(s: &str) -> String {
    karastella_core::brand::substitute(s).replace('▸', "›")
}

/// 翻一句複數句（Qt 版 `translate(ctx, "%n …", None, n)`；原文的 `%n` 換成數量）。數量是 1 時用單數形（英文才有差）。
/// 沒有區分註記；不在表裡的照原文。
pub fn tn(ctx: &str, src: &str, n: i64) -> String {
    let text = (|| {
        let i = tr_index(ctx, "", src)?;
        let one = n == 1;
        let k = if one {
            TR_KEYS
                .iter()
                .filter(|k| k.2.contains("%n"))
                .position(|k| k.0 == ctx && k.1.is_empty() && k.2 == src)?
        } else {
            i
        };
        TR_GET.with(|t| t.borrow().as_ref().and_then(|get| get(k as i32, one)))
    })()
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| src.to_string());
    glyph_safe(&text.replace("%n", &n.to_string()))
}

/// 介面語言（`[general] ui_language`；`system` 照作業系統的顯示語言，Qt 版 `karastella_qt.i18n.resolve`）→ 選 Slint 打包的翻譯。
/// 回傳實際用的語言（`zh-Hant-TW`／`ja`／`en`／`ko`）。要在建立第一個畫面之後呼叫。
pub fn select_language(layer: Option<&karastella_core::settings::Layer>) -> &'static str {
    let lang = language_of(layer);
    codes::set_language(lang);
    TR_COPY.with(|c| *c.borrow_mut() = None);
    // 繁中是原文；只有 Slint 內建元件（文字框的右鍵選單）的字要翻，選那一份（build.rs 的 STD_WIDGET_TR）
    let folder = if lang == "zh-Hant-TW" { "zh_TW" } else { lang };
    if let Err(e) = slint::select_bundled_translation(folder) {
        say!("介面語言 {lang}：沒有選成（{e}）");
    }
    lang
}

/// 照這份設定該用哪一種介面語言（只算，不換；看設定改了之後要不要重新啟動用）。
pub fn language_of(layer: Option<&karastella_core::settings::Layer>) -> &'static str {
    let setting = match layer.and_then(|l| l.get(&["general", "ui_language"])) {
        Some(karastella_core::settings::Value::Str(s)) => s.clone(),
        _ => "system".to_string(),
    };
    #[cfg(windows)]
    let system = karastella_shell::locale::ui_languages();
    #[cfg(target_os = "android")]
    let system: Vec<String> = android::system_lang().into_iter().collect();
    #[cfg(not(any(windows, target_os = "android")))]
    let system: Vec<String> = std::env::var("LANG").ok().into_iter().collect();
    karastella_view::lang::resolve(&setting, &system)
}

#[cfg(not(target_os = "android"))]
thread_local! {
    static OVERLAY_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 下一個建立的視窗是桌面歌詞的歌詞視窗：建立時不搶焦點、不出現在工作列。在 `LyricsView::new` 的前一行叫。
/// 只有那一個視窗這樣建（PV-440：否則桌面歌詞模式下設定視窗不出現在工作列）——
/// Qt 版也只有歌詞視窗是 `Tool`（overlay.py），設定、控制面板等其他視窗照常出現在工作列。
#[cfg(not(target_os = "android"))]
pub fn overlay_window_next() {
    OVERLAY_NEXT.with(|c| c.set(true));
}

/// 拿走「下一個是歌詞視窗」的記號（只有一個視窗拿得到）。
#[cfg(not(target_os = "android"))]
fn take_overlay_next() -> bool {
    OVERLAY_NEXT.with(|c| c.replace(false))
}

/// 繪製器：環境變數 `KARASTELLA_RENDERER=software` 一律用軟體繪製、`=opengl` 照 Slint 的預設；
/// 沒給時在 Windows 與 Linux 先試建一個 OpenGL context（Linux 試 EGL、再看 GLX），建不起來就改用軟體繪製——Slint 自己的退路
/// 只接得住「建得起來但版本不夠」，連 context 都建不起來時程式會打不開（karastella_shell::gl；Windows 、Linux 實測，
/// Linux 是 glutin panic）。
#[cfg(not(target_os = "android"))]
pub(crate) fn with_renderer(sel: slint::BackendSelector) -> slint::BackendSelector {
    match std::env::var("KARASTELLA_RENDERER").ok().as_deref() {
        Some("software") => {
            say!("繪製：軟體繪製（KARASTELLA_RENDERER）");
            return sel.renderer_name("software".into());
        }
        Some("opengl") => return sel,
        _ => {}
    }
    #[cfg(any(windows, target_os = "linux"))]
    if !karastella_shell::gl::context_possible() {
        say!("繪製：這台電腦建不起 OpenGL，改用軟體繪製");
        return sel.renderer_name("software".into());
    }
    sel
}

/// Linux：視窗報的識別名稱（Wayland 的 app id、X11 的 `WM_CLASS`），和 `.desktop` 的檔名相同，工作列才找得到圖示。
/// 選好後端之後、建立視窗之前叫；設不了只差圖示，不擋啟動。其他平台沒有這個概念，不做事。
#[cfg(not(target_os = "android"))]
pub(crate) fn set_desktop_id(app: karastella_core::brand::App) {
    if cfg!(target_os = "linux") {
        let _ = slint::set_xdg_app_id(karastella_core::brand::desktop_id(app));
    }
}

/// 選桌面的後端（winit；滑鼠穿透要經 winit 的視窗設）。`overlay`：桌面歌詞模式——歌詞視窗（[`overlay_window_next`] 標的那一個）
/// 建立時就不搶焦點、不出現在工作列（Qt 版 overlay.py 的 `WindowDoesNotAcceptFocus`、`Tool`）。要在建立任何視窗之前叫。
#[cfg(not(target_os = "android"))]
pub fn select_backend(overlay: bool) -> Result<(), slint::PlatformError> {
    let sel = with_renderer(slint::BackendSelector::new().backend_name("winit".into()));
    if !overlay {
        sel.select()?;
        set_desktop_id(karastella_core::brand::App::Lyrics);
        return Ok(());
    }
    sel.with_winit_window_attributes_hook(|attrs| {
        if !take_overlay_next() {
            return attrs;
        }
        let attrs = attrs.with_active(false);
        #[cfg(target_os = "windows")]
        let attrs = {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_skip_taskbar(true)
        };
        attrs
    })
    .select()?;
    set_desktop_id(karastella_core::brand::App::Lyrics);
    Ok(())
}

/// 滑鼠穿透（桌面歌詞平常的狀態：點下去落到後面的視窗）。Slint 在事件迴圈開始後才建立 winit 的視窗，所以等它建好再設；
/// 設好（或失敗）時叫 `done(結果)`。要在事件迴圈裡（或開始前）叫。
#[cfg(not(target_os = "android"))]
pub fn set_click_through(
    ui: &LyricsView,
    on: bool,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    use slint::winit_030::WinitWindowAccessor;
    let weak = ui.as_weak();
    let spawned = slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let w = ui.window().winit_window().await;
        // 視窗的參照用完就放掉（留著的話隱藏後視窗還會在畫面上）
        let r = match w {
            Ok(w) => {
                let r = w.set_cursor_hittest(!on).map_err(|e| e.to_string());
                // 分層視窗的屬性沒設過時 Windows 不畫它（一開始隱藏、之後才叫出來的情況）
                #[cfg(windows)]
                if let Some(h) = hwnd_of(&w)
                    && karastella_shell::winutil::fix_layered(h)
                {
                    println!("分層視窗：補設屬性");
                }
                r
            }
            Err(e) => Err(e.to_string()),
        };
        done(r);
    });
    if let Err(e) = spawned {
        eprintln!("滑鼠穿透：排不進事件迴圈（{e}）");
    }
}

/// 滑鼠穿透關著（`[overlay] click_through = false`；lyrics-ui §3.1「行為」）：不在互動模式也收滑鼠。
static SOLID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 滑鼠穿透關著嗎。
#[must_use]
pub fn solid() -> bool {
    SOLID.load(std::sync::atomic::Ordering::Relaxed)
}

/// 照設定開關滑鼠穿透（透明 KTV）：本體的右鍵選單與拖移跟著；互動模式中不動（結束時照新的）。
#[cfg(not(target_os = "android"))]
pub fn set_solid(ui: &LyricsView, on: bool, interactive: bool) {
    SOLID.store(on, std::sync::atomic::Ordering::Relaxed);
    ui.set_body_menu(on);
    ui.set_grabbable(on);
    if !interactive {
        set_click_through(ui, !on, |r| {
            if let Err(e) = r {
                println!("滑鼠穿透：沒切成（{e}）");
            }
        });
    }
}

/// 切換桌面歌詞的互動模式：關掉滑鼠穿透、畫外框與說明、拿到焦點（收 Esc）；結束時回到穿透（設定關掉穿透時不回）。
#[cfg(not(target_os = "android"))]
pub fn set_interactive(ui: &LyricsView, on: bool, hint: &str) {
    ui.set_hint(hint.into());
    ui.set_interactive(on);
    set_click_through(ui, !on && !solid(), |r| {
        if let Err(e) = r {
            println!("互動模式：滑鼠穿透沒切成（{e}）");
        }
    });
    if on {
        use slint::winit_030::WinitWindowAccessor;
        ui.window().with_winit_window(|w| w.focus_window());
    }
}

/// 視窗現在有沒有焦點（系統的視窗還沒建立時算有：剛要顯示）。
#[cfg(windows)]
pub(crate) fn has_focus(win: &slint::Window) -> bool {
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(|w| w.has_focus()).unwrap_or(true)
}

/// 叫出來的視窗拉到最前並給焦點：已經開著時再叫一次也一樣；縮到最小的先還原。
/// Windows 會擋背景程式搶前景（只要求焦點時視窗留在別的視窗下面）：先暫時設成最上層再取消、再要求前景。
/// Android 只有一個視窗（design/tablet-adaptation §9 A-3）：什麼都不做。
#[cfg(target_os = "android")]
pub fn raise(_win: &slint::Window) {}

/// 沒有 winit 的繪製（`ui-shots`）時什麼都不做。
#[cfg(not(target_os = "android"))]
pub fn raise(win: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    if win.is_minimized() {
        win.set_minimized(false);
    }
    win.with_winit_window(|w| {
        #[cfg(windows)]
        if let Some(h) = hwnd_of(w) {
            karastella_shell::winutil::bring_to_front(h);
        }
        w.focus_window();
    });
}

/// 標題列閃一下（開著對話框時按了主視窗，同系統的對話框）。只有 Windows；其他平台帶到前面就好。
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn flash(win: &slint::Window) {
    #[cfg(windows)]
    if let Some(h) = native_handle(win) {
        karastella_shell::winutil::flash_caption(h);
    }
}

/// 視窗代號（Windows 的 HWND）；視窗還沒真的建立、其他平台時沒有。
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn native_handle(win: &slint::Window) -> Option<isize> {
    #[cfg(windows)]
    {
        use slint::winit_030::WinitWindowAccessor;
        win.with_winit_window(hwnd_of).flatten()
    }
    #[cfg(not(windows))]
    None
}

/// 系統的視窗建立了沒（元件顯示過；Slint 到事件迴圈裡才建立）。
#[cfg_attr(target_os = "android", allow(unused_variables))]
pub(crate) fn has_native_window(win: &slint::Window) -> bool {
    #[cfg(not(target_os = "android"))]
    {
        use slint::winit_030::WinitWindowAccessor;
        win.has_winit_window()
    }
    #[cfg(target_os = "android")]
    true
}

/// 對話框掛在主視窗上（Windows 的擁有者視窗）。其他平台沒有對應的做法（winit），靠「按一下把它帶到前面」。
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn set_owner(dialog: isize, main: isize) {
    #[cfg(windows)]
    karastella_shell::winutil::set_owner(dialog, main);
}

/// 這個視窗所在的螢幕扣掉工作列的範圍（左, 上, 寬, 高；螢幕像素）。只有 Windows 知道，其他平台不限制。
#[cfg_attr(not(windows), allow(unused_variables))]
pub(crate) fn work_area(main: Option<isize>) -> Option<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    {
        karastella_shell::winutil::work_area_of(main?)
    }
    #[cfg(not(windows))]
    None
}

/// 測試用：過 `ms` 毫秒之後關掉這個視窗開著的原生選單（karastella-shell 的 `cancel_mode_later`）。
#[cfg(all(windows, kt_studio))]
pub(crate) fn cancel_menus_later(win: &slint::Window, ms: u64) {
    use slint::winit_030::WinitWindowAccessor;
    win.with_winit_window(|w| {
        if let Some(h) = hwnd_of(w) {
            karastella_shell::winutil::cancel_mode_later(h, ms);
        }
    });
}

/// 測試用：讓這個視窗收到「縮放改變」（`to_dpi`；karastella-shell 的 `simulate_dpi_change`）。
#[cfg(windows)]
pub fn simulate_dpi(win: &slint::Window, to_dpi: u32) {
    use slint::winit_030::WinitWindowAccessor;
    let from = (win.scale_factor() * 96.0).round() as u32;
    win.with_winit_window(|w| {
        if let Some(h) = hwnd_of(w) {
            karastella_shell::winutil::simulate_dpi_change(h, from, to_dpi);
        }
    });
}

/// winit 視窗的 HWND。
#[cfg(windows)]
fn hwnd_of(w: &slint::winit_030::winit::window::Window) -> Option<isize> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

thread_local! {
    /// 最後一次拖移或拉寬度的時刻：拖移中（0.3 秒內）擺視窗的計時器只記錄、不重擺（不然視窗被夾回原本的螢幕）
    static LAST_DRAG: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    /// 你拖移或拉過寬度，擺視窗的計時器還沒記下：只有這時視窗動了才算你的（系統在螢幕接上、拔掉時也會搬視窗）
    static BY_USER: Cell<bool> = const { Cell::new(false) };
    /// 按鍵改過寬度（[`step_overlay_width`]），還沒存
    static STEPPED: Cell<bool> = const { Cell::new(false) };
}

/// 記下：這一步是你拖的、拉的。
fn note_drag() {
    LAST_DRAG.with(|c| c.set(Some(std::time::Instant::now())));
    BY_USER.with(|c| c.set(true));
}

/// 正在拖移或拉寬度（最後一步在 0.3 秒內）。
#[cfg(windows)]
fn dragging() -> bool {
    LAST_DRAG.with(|c| {
        c.get()
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(300))
    })
}

/// 互動模式的拖移：這一步滑鼠相對按下時移了 (dx, dy)（邏輯像素）→ 視窗跟著移。不用視窗系統的拖移
/// （`drag_window` 在 Windows 上跑自己的迴圈，畫面執行緒停住、歌詞凍住）。
/// 位置的記住照舊由位置追蹤的計時器做（[`track_overlay`]）。
pub fn drag_by(ui: &LyricsView, dx: f32, dy: f32) {
    note_drag();
    let s = ui.window().scale_factor();
    let p = ui.window().position();
    ui.window().set_position(slint::PhysicalPosition::new(
        p.x + (dx * s).round() as i32,
        p.y + (dy * s).round() as i32,
    ));
}

/// 互動模式拉寬度（左邊的把手：寬度減 dx、左緣跟著移；右邊：寬度加 dx）。最窄 200 邏輯像素。
pub fn resize_by(ui: &LyricsView, left: bool, dx: f32) {
    note_drag();
    let s = ui.window().scale_factor();
    let sz = ui.window().size();
    let p = ui.window().position();
    let d = (dx * s).round() as i32;
    let min = (200.0 * s) as i32;
    let w = i32::try_from(sz.width).unwrap_or(i32::MAX);
    let nw = if left { w - d } else { w + d }.max(min);
    if nw == w {
        return;
    }
    if left {
        ui.window()
            .set_position(slint::PhysicalPosition::new(p.x + (w - nw), p.y));
    }
    ui.window().set_size(slint::PhysicalSize::new(
        u32::try_from(nw).unwrap_or(1),
        sz.height,
    ));
}

/// 熱鍵的個數（[`HOTKEY_NAMES`] 的長度；指派的陣列照它開）。
pub const HOTKEY_COUNT: usize = 7;

/// 全域熱鍵的名稱（Qt 版 `hotkeys.NAMES`；id 是它的位置）。預設不指派，照 `[overlay.hotkeys]` 註冊。
pub const HOTKEY_NAMES: [&str; HOTKEY_COUNT] = [
    "visible",
    "interactive",
    "adjust_plus10",
    "adjust_minus10",
    "adjust_reset",
    // 點一下對齊（預設不指派）：按下那一刻就是一句開始唱的時候
    "align",
    "menu",
];

/// 預設指派的熱鍵（叫出桌面歌詞選單——檔案總管當掉、系統匣圖示不見時的退路；PV-173，和 Qt 版 `hotkeys.DEFAULTS` 一樣）。
/// 設定裡寫空字串＝你明確不要。
pub const HOTKEY_DEFAULTS: [(&str, &str); 1] = [("menu", "Ctrl+Alt+Shift+L")];

/// `[overlay.hotkeys]`：每個熱鍵（照 [`HOTKEY_NAMES`] 的順序）指派的按鍵字串；沒指派是 None。
pub fn hotkey_mapping(
    layer: Option<&karastella_core::settings::Layer>,
) -> [Option<String>; HOTKEY_COUNT] {
    let mut out: [Option<String>; HOTKEY_COUNT] = Default::default();
    let empty = std::collections::BTreeMap::new();
    let h = match layer.and_then(|l| l.get(&["overlay"])) {
        Some(karastella_core::settings::Value::Table(t)) => match t.get("hotkeys") {
            Some(karastella_core::settings::Value::Table(h)) => h.clone(),
            _ => empty,
        },
        _ => empty,
    };
    for (i, n) in HOTKEY_NAMES.iter().enumerate() {
        match h.get(*n) {
            Some(karastella_core::settings::Value::Str(s)) if !s.trim().is_empty() => {
                out[i] = Some(s.trim().to_string());
            }
            // 寫了（空字串）＝你明確不要
            Some(_) => {}
            None => {
                out[i] = HOTKEY_DEFAULTS
                    .iter()
                    .find(|(k, _)| k == n)
                    .map(|(_, v)| (*v).to_string());
            }
        }
    }
    out
}

#[cfg(windows)]
thread_local! {
    /// 每個熱鍵註冊的結果：none／ok／taken／invalid／failed（設定的熱鍵頁顯示；lyrics-ui §3.5）
    static HOTKEY_STATES: std::cell::Cell<[&'static str; HOTKEY_COUNT]> =
        const { std::cell::Cell::new(["none"; HOTKEY_COUNT]) };
}

/// 每個熱鍵註冊的結果（照 [`HOTKEY_NAMES`] 的順序；[`apply_hotkeys`] 的紀錄）。
#[cfg(windows)]
#[must_use]
pub fn hotkey_states() -> [&'static str; HOTKEY_COUNT] {
    HOTKEY_STATES.with(std::cell::Cell::get)
}

/// 照指派（`want`）註冊全域熱鍵（Windows；Qt 版 `hotkeys.apply`）：和現在的（`have`）不一樣的重新註冊、拿掉的取消；
/// 第一次有指派時才開熱鍵的執行緒（預設不指派，就不開）。註冊不了的印出來。
#[cfg(windows)]
pub fn apply_hotkeys(
    hk: &mut Option<karastella_shell::hotkey::Hotkeys>,
    have: &mut [Option<String>; HOTKEY_COUNT],
    want: [Option<String>; HOTKEY_COUNT],
) -> Vec<(&'static str, String, &'static str)> {
    // 註冊不了的：（熱鍵名, 按鍵, 原因 taken／invalid／failed）；給記錄檔（overlay.hotkey_failed）
    let mut failed = Vec::new();
    if hk.is_none() {
        if want.iter().all(Option::is_none) {
            return failed;
        }
        *hk = karastella_shell::hotkey::Hotkeys::start().ok();
    }
    let Some(h) = hk.as_ref() else {
        return failed;
    };
    let mut states = hotkey_states();
    for (i, (old, new)) in have.iter_mut().zip(want).enumerate() {
        if *old == new {
            continue;
        }
        states[i] = "none";
        match &new {
            Some(text) => {
                use karastella_shell::hotkey::Outcome;
                let r = h.register(i as i32, text);
                println!("熱鍵 {}（{text}）：{r:?}", HOTKEY_NAMES[i]);
                let why = match r {
                    Outcome::Ok => None,
                    Outcome::Taken => Some("taken"),
                    Outcome::Invalid => Some("invalid"),
                    Outcome::Failed(_) => Some("failed"),
                };
                states[i] = why.unwrap_or("ok");
                if let Some(why) = why {
                    failed.push((HOTKEY_NAMES[i], text.clone(), why));
                }
            }
            None => {
                h.unregister(i as i32);
                println!("熱鍵 {}：取消", HOTKEY_NAMES[i]);
            }
        }
        *old = new;
    }
    HOTKEY_STATES.with(|s| s.set(states));
    failed
}

/// 註冊不了的熱鍵寫進記錄檔（Qt 版 `overlay.hotkey_failed`）。
#[cfg(windows)]
pub(crate) fn log_hotkeys(log: &mut logs::Logger, failed: &[(&'static str, String, &'static str)]) {
    for (name, text, why) in failed {
        log.event(
            karastella_core::diag::Severity::Warning,
            "overlay.hotkey_failed",
            &format!("hotkey {name} could not be registered: {why}"),
            &[("hotkey", name), ("keys", text), ("reason", why)],
        );
    }
}

/// 沒有時間的單位（翻譯、羅馬字的整行）：永遠不掃。
const NEVER: f32 = f32::MAX;

/// 核心的顯示時間軸接成 Presenter 要的 [`Timeline`]。
pub struct LyricsTimeline(pub Display);

impl Timeline for LyricsTimeline {
    type Scene = Scene;
    fn scene_at(&self, t: i64) -> (Scene, i64, Option<i64>) {
        let s = self.0.scene_at(t);
        let (lo, hi) = (s.valid_from, s.valid_until);
        (s, lo, (hi < i64::MAX).then_some(hi))
    }
    fn align_offset(&self, song_pos: i64, offset: i64) -> Option<(i64, i64)> {
        self.0.align_offset(song_pos, offset)
    }
}

/// `#RRGGBB` → Slint 的顏色（不合的當白色；角色樣式已經檢查過值域）。
fn color(hex: &str) -> slint::Color {
    let h = hex.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0xffffff);
    if h.len() == 8 {
        // #AARRGGBB（陰影）
        return slint::Color::from_argb_u8(
            (v >> 24) as u8,
            (v >> 16) as u8,
            (v >> 8) as u8,
            v as u8,
        );
    }
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// 一份顯示視圖 → Slint 的列。單位沒寫開始時接前一個的結束；沒寫結束時接下一個的開始（再沒有就開始＋300 ms）。
/// 這種文字給 Slint 的字型名：清單的第一個（Slint 一段文字只收一個字型名；後面的由 Slint 的備援補）。
/// 清單是空的（系統預設）時用系統的介面字型，和 Qt 版一樣（PV-129）。
fn family_of(fonts: &FontTable, font: Font) -> slint::SharedString {
    fonts
        .families(font)
        .first()
        .map_or_else(default_family, |s| s.as_str().into())
}

/// 系統的介面字型（Windows：訊息字型；其他平台先交給 Slint 的預設）。只查一次。
fn default_family() -> slint::SharedString {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(windows)]
        {
            karastella_shell::uifont::message_font_family().unwrap_or_default()
        }
        #[cfg(not(windows))]
        {
            String::new()
        }
    })
    .as_str()
    .into()
}

/// 視窗樣式的背景色：設定的 `window_background`（沒設＝系統的視窗色；查不到＝深灰），不透明度照 `opacity`。
pub fn window_background(look: &Look) -> slint::Color {
    // 系統的視窗色只在 Windows 查得到（其他平台沒設就是深灰）
    #[cfg(windows)]
    let hex = look
        .window_background
        .clone()
        .or_else(|| Some(karastella_shell::theme::system_colors().window));
    #[cfg(not(windows))]
    let hex = look.window_background.clone();
    let c = hex.map_or(slint::Color::from_rgb_u8(0x10, 0x14, 0x18), |h| color(&h));
    let a = (255.0 * look.opacity as f64 / 100.0).round() as u8;
    slint::Color::from_argb_u8(a, c.red(), c.green(), c.blue())
}

/// 字的墨水往某一邊最多超出字框多少：各角色（含ルビ）的外框粗細＋陰影往那一邊的位移（陰影也描外框），取最大。
/// `toward`：陰影在那一邊的位移（正＝往那一邊）。 「一階一階調大陰影、外框，可視內容都不應該被裁切」：
/// 原本只算陰影、沒算外框，下緣也只固定留 8 px（陰影往下 20 px 時最下面一句被切掉；PV-436）。
fn ink_reach(look: &Look, toward: impl Fn(&karastella_view::style::Paint) -> f64) -> f64 {
    let mut d: f64 = 0.0;
    for role in [
        "main",
        "next",
        "simultaneous",
        "reading",
        "romanization",
        "translation",
        "hint",
    ] {
        let st = karastella_view::style::row_style(
            &look.roles,
            role,
            look.scale_percent,
            &look.unsung,
            &look.sung,
        );
        for p in [&st.body, &st.ruby] {
            let o = if p.outline.is_empty() {
                0.0
            } else {
                p.outline_w.max(0.0)
            };
            let s = if p.shadow.is_empty() {
                0.0
            } else {
                toward(p).max(0.0)
            };
            // 字形本身超出字框的部分（「J」的鉤、斜體般的長筆畫、g y p 的下緣）：以前被每段字自己的字框切掉，
            // 字框留邊之後會畫出來（左上曾被切掉），視窗也要留得下。照字級的 12%（GLYPH_OVERHANG）
            d = d.max(o + s + p.px * GLYPH_OVERHANG);
        }
    }
    d
}

/// 名牌裡讀音那一截：（往下移多少, 讀音那一條的高），讀音字級 `rfs` 的 0.35 倍與 1.2 倍（四捨五入到整數像素）。
/// 以前讀音貼著名牌的框，看起來過高。名牌總高不變（長高會壓到上一句）：
/// 讀音往下移，名字那一截少同樣的高、在剩下的高裡置中（名字上下本來就有留白）。
#[must_use]
pub fn plate_ruby_band(rfs: f64) -> (f64, f64) {
    ((rfs * 0.35).round(), (rfs * 1.2).round())
}

/// 字形最多超出字框多少（字級的比例）：出圖的裁切檢查（bleed-*、scale-*）照它驗。
pub const GLYPH_OVERHANG: f64 = 0.12;

/// 左右留的邊（Qt 版 `sideBleedOf`）：2 px＋墨水往那一邊超出多少（[`ink_reach`]），無條件進位。`sign`：-1＝左、1＝右。
pub fn side_bleed(look: &Look, sign: f64) -> f32 {
    (2.0 + ink_reach(look, |p| sign * p.shadow_dx)).ceil() as f32
}

/// 上下至少留的邊（PV-436）：2 px＋墨水往那一邊超出多少，無條件進位。`sign`：-1＝上、1＝下。
/// 畫面端另外有自己的下限（上面是前奏倒數的點、下面 8 px），取大的。
pub fn bleed_y(look: &Look, sign: f64) -> f32 {
    (2.0 + ink_reach(look, |p| sign * p.shadow_dy)).ceil() as f32
}

/// 四邊留的邊一起設（桌面歌詞、Studio 預覽、Android 的桌面歌詞共用）。
pub fn set_bleeds(ui: &dyn LyricsSurface, look: &Look) {
    ui.set_side_left(side_bleed(look, -1.0));
    ui.set_side_right(side_bleed(look, 1.0));
    ui.set_bleed_top(bleed_y(look, -1.0));
    ui.set_bleed_bottom(bleed_y(look, 1.0));
}

/// 桌面：把程式附的字型與使用者字型資料夾註冊進 Slint 的字型集合（design/font-library §1；Qt 版 `fontlib.py` 的 Rust 版）。
/// 程式附的字型：`KARASTELLA_PROGRAM_FONTS`（開發版）或程式資料夾的 `fonts/`，只載入字型包裡用得到的字型家族（明體包、黑體包，
/// [`karastella_view::fonts::pack_families`]）；使用者字型資料夾（設定資料夾的 `fonts/`）與額外資料夾全部載入；同名用哪一份、
/// 停用、改用照設定的 `[fonts]`（[`fontlibrary`]）。回登記了的字型家族。要在選好後端之後、第一次建字型表之前叫。
#[cfg(not(target_os = "android"))]
pub fn register_font_folders(config_dir: Option<&std::path::Path>) -> Vec<String> {
    use karastella_view::fonts::{Style, pack_families};
    let program = std::env::var_os("KARASTELLA_PROGRAM_FONTS")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            karastella_core::settings::location::program_dir()
                .map(|p| p.join("fonts"))
                .filter(|p| p.is_dir())
        })
        .or_else(dev_fontpack);
    let layer = config_dir
        .and_then(|d| karastella_core::sandbox::ConfigDir::open(d, false).ok())
        .map(|d| karastella_core::settings::store::load(&d).layer);
    let families = fontlibrary::start(config_dir, program, layer.as_ref());
    // 裝了哪些字型包（PV-415；系統裝的也算）：沒設字型風格時照它選預設
    let all = installed_families();
    let has = |s: Style| {
        [Font::Ja, Font::ZhHant, Font::Ko]
            .into_iter()
            .flat_map(|f| pack_families(s, f).iter())
            .all(|f| all.contains(*f) || fontlibrary::present(f))
    };
    karastella_view::fonts::set_available_packs(has(Style::Mincho), has(Style::Gothic));
    families
}

/// 開發版（執行檔在工作區的 `target/<debug|release>/`、旁邊沒有 `fonts/`）：用 `cargo xtask studio` 排好的 `target/studio/fonts/`
/// （明體包＋黑體包），沒有時用 `tools/fontpack.py` 產生的明體包 `target/fontpack/mincho/`；開發時跑的 Studio、桌面歌詞與出圖
/// 和正式版一樣預設明體。
#[cfg(not(target_os = "android"))]
fn dev_fontpack() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let target = exe
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "target"))?;
    [
        target.join("studio").join("fonts"),
        target.join("fontpack").join("mincho"),
    ]
    .into_iter()
    .find(|p| p.is_dir())
}

/// 可以用的字型：系統裝了的與我們載入的，停用的、已經拿掉的不列（Slint 畫字用的那一份字型集合；要在建好視窗之後叫）。
pub fn installed_families() -> HashSet<String> {
    let off = fontlibrary::hidden();
    let mut c = slint::fontique_012::shared_collection();
    c.family_names()
        .filter(|f| !off.contains(*f))
        .map(str::to_string)
        .collect()
}

/// 設定的樣式包（`[overlay] skin`，和 Qt 版同一個鍵）：`builtin:<名稱>` 或你工作目錄 `skins/` 底下的資料夾名；
/// 沒寫＝不用樣式包（Rust 版照內建預設；暫定 PV-161——Qt 版沒寫時用 `builtin:ktv-classic`）。
#[must_use]
pub fn skin_id_of(layer: Option<&karastella_core::settings::Layer>) -> Option<String> {
    match layer?.get(&["overlay"])? {
        karastella_core::settings::Value::Table(t) => match t.get("skin") {
            Some(karastella_core::settings::Value::Str(s)) if !s.trim().is_empty() => {
                Some(s.trim().to_string())
            }
            _ => None,
        },
        _ => None,
    }
}

/// 內建樣式包的資料夾（Qt 版的 `apps/karastella_qt/skins/`，兩邊共用同一份）：照執行檔往上找、再照目前的資料夾。
#[must_use]
pub fn builtin_skin_root() -> Option<std::path::PathBuf> {
    let rel = std::path::Path::new("apps")
        .join("karastella_qt")
        .join("skins");
    let mut tries = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        tries.extend(exe.ancestors().skip(1).take(5).map(|a| a.join(&rel)));
    }
    if let Ok(cwd) = std::env::current_dir() {
        tries.push(cwd.join(&rel));
    }
    tries.into_iter().find(|p| p.is_dir())
}

/// 內建的樣式包（資料夾名，和 Qt 版 `skinpack.BUILTINS` 一樣）。
pub const BUILTIN_SKINS: [&str; 2] = ["ktv-classic", "minimal-window"];

/// 你的樣式包放在哪：工作目錄（`[general] workdir`）的 `skins/`。
fn user_skin_root(layer: Option<&karastella_core::settings::Layer>) -> Option<std::path::PathBuf> {
    match layer?.get(&["general", "workdir"])? {
        karastella_core::settings::Value::Str(w) if !w.is_empty() => {
            Some(std::path::Path::new(w).join("skins"))
        }
        _ => None,
    }
}

/// 樣式包的代號 → 資料夾（認不得、不存在回 None；名稱裡有路徑分隔符或以 `.` 開頭的不認）。
#[must_use]
pub fn skin_dir(
    id: &str,
    layer: Option<&karastella_core::settings::Layer>,
) -> Option<std::path::PathBuf> {
    let d = if let Some(name) = id.strip_prefix("builtin:") {
        if !BUILTIN_SKINS.contains(&name) {
            return None;
        }
        builtin_skin_root()?.join(name)
    } else {
        if id.contains(['/', '\\']) || id.starts_with('.') {
            return None;
        }
        user_skin_root(layer)?.join(id)
    };
    d.is_dir().then_some(d)
}

/// 目前的字型表發現缺字的文字（代號；設定的字型頁照它標）。字型表重建時清掉。
static LACKING: std::sync::Mutex<std::collections::BTreeSet<&'static str>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// 這種文字（`[overlay.script_font_map]` 的代號）有沒有缺字。
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn lacks_glyphs(code: &str) -> bool {
    LACKING.lock().is_ok_and(|m| m.contains(code))
}

/// 樣式包資料夾裡每個檔的相對路徑、大小與修改時間湊成的一個數（變了＝改過；找不到資料夾時是 0）。
/// 檔案數有上限（和樣式包的上限同一級），讀得很快。
#[must_use]
pub fn skin_stamp(id: &str, layer: Option<&karastella_core::settings::Layer>) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(root) = skin_dir(id, layer) else {
        return 0;
    };
    let mut files: Vec<(String, u64, Option<std::time::SystemTime>)> = Vec::new();
    let mut dirs = vec![(root.clone(), 0u8)];
    while let Some((d, depth)) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            if files.len() >= 1000 {
                break;
            }
            let (path, Ok(kind)) = (e.path(), e.file_type()) else {
                continue;
            };
            if kind.is_dir() && depth < 4 {
                dirs.push((path.clone(), depth + 1));
            }
            let meta = e.metadata().ok();
            files.push((
                path.strip_prefix(&root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned(),
                meta.as_ref()
                    .filter(|_| kind.is_file())
                    .map_or(0, |m| m.len()),
                meta.filter(|_| kind.is_file())
                    .and_then(|m| m.modified().ok()),
            ));
        }
    }
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut h);
    h.finish().max(1)
}

/// 你工作目錄 `skins/` 底下的樣式包（有 `skin.toml` 的資料夾名，照名稱排）。
#[must_use]
pub fn user_skins(layer: Option<&karastella_core::settings::Layer>) -> Vec<String> {
    let Some(root) = user_skin_root(layer) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .filter_map(Result::ok)
        .filter(|e| e.path().join("skin.toml").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

/// 讀一個樣式包（核心的 `skin::load_dir`：唯讀、驗證過）：附的字型註冊進 Slint 的字型集合（整個行程共用），
/// 回傳樣式包的 `[overlay]`（交給 [`karastella_view::skin::layer_with`] 和你的設定分層）。要在選好後端之後叫。
pub fn load_skin(dir: &std::path::Path) -> Result<karastella_core::settings::Value, String> {
    let installed: Vec<String> = installed_families().into_iter().collect();
    let skin = karastella_core::skin::load_dir(dir, &installed)
        .map_err(|r| format!("樣式包讀不了（{}）：{}", r.reason, r.detail))?;
    let mut c = slint::fontique_012::shared_collection();
    for f in &skin.fonts {
        if let Some(bytes) = skin.files.get(&f.file) {
            let blob = slint::fontique_012::fontique::Blob::new(std::sync::Arc::new(bytes.clone()));
            let got = c.register_fonts(blob, None);
            println!("樣式包的字型：{}（{} 個字型家族）", f.family, got.len());
        }
    }
    fontlibrary::set_skin(skin.fonts.iter().map(|f| f.family.clone()).collect());
    for n in &skin.notes {
        println!("樣式包：{} {}", n.code, n.what);
    }
    println!("樣式包：{}", skin.name);
    Ok(karastella_view::skin::from_json(&skin.overlay))
}

/// 樣式包寫的 `[overlay]`（設定畫面顯示實際生效的值用）：只讀，不登記它附的字型；找不到、不能用時 None。
#[cfg_attr(not(any(windows, target_os = "android")), allow(dead_code))]
pub(crate) fn skin_overlay(
    id: &str,
    layer: Option<&karastella_core::settings::Layer>,
) -> Option<karastella_core::settings::Value> {
    let skin = karastella_core::skin::load_dir(&skin_dir(id, layer)?, &[]).ok()?;
    Some(karastella_view::skin::from_json(&skin.overlay))
}

/// 高對比現在開著嗎：`[overlay] high_contrast`＝`on`／`off`，`system`（預設）跟著系統。
#[must_use]
pub fn contrast_on(layer: Option<&karastella_core::settings::Layer>) -> bool {
    let set = karastella_view::look::high_contrast_setting(layer.and_then(|l| l.get(&["overlay"])));
    #[cfg(windows)]
    return set.unwrap_or_else(karastella_shell::theme::high_contrast);
    #[cfg(target_os = "android")]
    return set.unwrap_or_else(|| SYSTEM_CONTRAST.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(not(any(windows, target_os = "android")))]
    return set.unwrap_or(false);
}

/// Android 系統的高對比開著嗎（App 由 [`intent::system_contrast`] 每秒問、浮動歌詞由服務報）。
#[cfg(target_os = "android")]
pub(crate) static SYSTEM_CONTRAST: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 這一層設定的外觀；高對比照 `[overlay] high_contrast`（`on`／`off`／`system`＝跟著系統；Qt 版 `high_contrast`、
/// `apply_style`）。高對比時用系統的文字色、反白色、視窗色（Windows：`karastella_shell::theme::system_colors`，PV-130）。
pub fn look_for(layer: Option<&karastella_core::settings::Layer>) -> Look {
    let overlay = layer.and_then(|l| l.get(&["overlay"]));
    if !contrast_on(layer) {
        return karastella_view::look::look(overlay);
    }
    #[cfg(windows)]
    let c = {
        // Qt 版用它目前調色盤的顏色：系統開了高對比時就是高對比的系統色，沒開（你強制開）時是一般的調色盤
        let s = karastella_shell::theme::system_colors();
        karastella_view::look::Contrast {
            text: s.text,
            highlight: s.highlight,
            highlighted: s.highlighted,
            window: s.window,
        }
    };
    #[cfg(not(windows))]
    let c = karastella_view::look::Contrast {
        text: "#ffffff".into(),
        highlight: "#ffff00".into(),
        highlighted: "#000000".into(),
        window: "#000000".into(),
    };
    karastella_view::look::look_with(overlay, Some(&c))
}

/// 你的設定那一層換上套了樣式包的 `[overlay]`，系統色換成實際顏色（Windows：`karastella_shell::theme`，PV-130；
/// 其他平台先照原樣）。
pub fn skinned(
    layer: Option<&karastella_core::settings::Layer>,
    skin_overlay: &karastella_core::settings::Value,
) -> karastella_core::settings::Layer {
    #[cfg(windows)]
    let colors = karastella_shell::theme::system_colors();
    let system = |name: &str| -> Option<String> {
        #[cfg(windows)]
        {
            match name {
                "system:window" => Some(colors.window.clone()),
                "system:text" => Some(colors.text.clone()),
                "system:highlight" => Some(colors.highlight.clone()),
                _ => None,
            }
        }
        // Android：照系統的配色（深色模式、強調色；android::system_color，PV-310）
        #[cfg(target_os = "android")]
        {
            crate::android::system_color(name)
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = name;
            None
        }
    };
    karastella_view::skin::layer_with_colors(layer, skin_overlay, &system)
}

/// 桌面歌詞模式：照 `[overlay.layout]` 把視窗放在主螢幕的可用範圍裡、高度跟著內容（Qt 版 `overlay.py` 的 `place`）。
/// 位置或大小變了才動；回傳現在的位置與大小（螢幕像素）。只在 Windows（螢幕的可用範圍由平台薄層查）。
#[cfg(windows)]
/// `moved`：拖移過的位置（相對可用範圍的左上角，螢幕像素；Qt 版「拖移過的位置優先、還是夾在螢幕裡」）。
pub fn fit_overlay(
    ui: &LyricsView,
    layout: &karastella_view::place::Layout,
    main_px: f64,
    moved: Option<(i64, i64)>,
    width: Option<i64>,
) -> Option<(karastella_view::place::Rect, karastella_view::place::Rect)> {
    let (x, y, w, h) = karastella_shell::screen::work_area_for(layout.monitor.as_deref())?;
    let scale = f64::from(ui.window().scale_factor());
    // 版面的數字是邏輯像素（和 Qt 版一樣）：換成螢幕像素再算
    let sc = |v: i64| (v as f64 * scale).round() as i64;
    let mut lay = layout.clone();
    lay.margin = sc(layout.margin);
    lay.max_width = sc(layout.max_width);
    let area = karastella_view::place::Rect { x, y, w, h };
    // 內容的高已含上下各 8 px（Slint 的 padding）：換成螢幕像素、扣掉 place 會加回的那一份
    let content =
        karastella_view::place::content_for_place(f64::from(ui.get_content_height()), scale);
    let r =
        karastella_view::place::place(&lay, area, content.max(0.0), main_px * scale, moved, width);
    let win = ui.window();
    let (pos, size) = (win.position(), win.size());
    if (i64::from(pos.x), i64::from(pos.y)) != (r.x, r.y) {
        win.set_position(slint::PhysicalPosition::new(r.x as i32, r.y as i32));
    }
    if (i64::from(size.width), i64::from(size.height)) != (r.w, r.h) {
        win.set_size(slint::PhysicalSize::new(r.w as u32, r.h as u32));
    }
    Some((r, area))
}

/// 存拖過的位置與拉過的寬度：（螢幕的識別, 位置, 寬度），邏輯像素。
pub type SavePlace = Rc<dyn Fn(&str, Option<(i64, i64)>, Option<i64>)>;

/// 你拖過的位置與調過的寬度（螢幕像素；位置相對可用範圍的左上角）。擺視窗的計時器與按鍵共用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    pub moved: Option<(i64, i64)>,
    pub width: Option<i64>,
}

/// 桌面歌詞模式：每 100 ms 照版面擺一次視窗（內容高度變了、換頁時跟著變；位置大小沒變就不動）。
/// 你拖移、拉寬度（[`drag_by`]、[`resize_by`]）之後記進 `fit`；別的原因動了（螢幕接上、拔掉時系統搬的）照版面擺回去。
/// 回傳的計時器要留著（丟掉就停）。第一次擺好時印出位置與大小。
#[cfg(windows)]
/// `conf`：版面與主歌詞字級（設定改了時換掉）；拖過的位置、拉過的寬度也記進它的 `positions`、`widths`，換螢幕再換回來時照它。
/// `save`：拖過的位置或拉過的寬度停了 0.5 秒後交出去存（螢幕的識別、位置、寬度；邏輯像素，Qt 版
/// `[overlay.layout] positions`、`widths` 的寫法）；None＝不存。啟動時照設定裡這個螢幕記住的擺。
pub fn keep_fitted(
    ui: &LyricsView,
    conf: Rc<RefCell<(karastella_view::place::Layout, f64)>>,
    fit: Rc<Cell<Fit>>,
    save: Option<SavePlace>,
) -> slint::Timer {
    let weak = ui.as_weak();
    let mut told = false;
    let mut restored = false;
    // 要存的（變了的時刻）
    let mut dirty: Option<std::time::Instant> = None;
    let mut last: Option<(i64, i64)> = None;
    let mut last_w: Option<i64> = None;
    let mut last_scale: Option<f64> = None;
    let mut last_mon: Option<String> = None;
    // 不是你拖的換螢幕之後不久：縮放也會跟著變，那時一樣照記住的擺
    let mut hopped: Option<std::time::Instant> = None;
    let t = slint::Timer::default();
    t.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            // 隱藏時不追蹤：視窗第一次露出來時在系統預設的位置，不能當成使用者拖過（否則一開始隱藏、
            // 叫出來會看不到）；露出後的第一次照設定擺好
            if !ui.window().is_visible() {
                last = None;
                last_w = None;
                return;
            }
            let pos = ui.window().position();
            let now = (i64::from(pos.x), i64::from(pos.y));
            let mut f = fit.get();
            let by_user = BY_USER.with(|c| c.replace(false));
            if STEPPED.with(|c| c.replace(false)) {
                dirty = Some(std::time::Instant::now());
            }
            // 拖到別的螢幕（Qt 版 `screen_under_window`）：你移過視窗、視窗中心落在另一個螢幕上 → 那個螢幕就是之後要顯示的，
            // 位置照它換算（不然放手時被夾回原本的螢幕）。記住它由存位置時一起寫
            if by_user && last.is_some_and(|l| l != now) {
                let size = ui.window().size();
                let (cx, cy) = (
                    now.0 + i64::from(size.width) / 2,
                    now.1 + i64::from(size.height) / 2,
                );
                if let Some(m) = karastella_shell::screen::monitor_at(cx, cy) {
                    let cur =
                        karastella_shell::screen::monitor_for(conf.borrow().0.monitor.as_deref())
                            .map(|c| c.id());
                    if cur.as_deref() != Some(m.id().as_str()) {
                        println!("換到螢幕：{}", m.id());
                        conf.borrow_mut().0.monitor = Some(m.id());
                    }
                }
            }
            let (layout, main_px) = conf.borrow().clone();
            let area_of = || karastella_shell::screen::work_area_for(layout.monitor.as_deref());
            let scale = f64::from(ui.window().scale_factor());
            let mon_id =
                karastella_shell::screen::monitor_for(layout.monitor.as_deref()).map(|m| m.id());
            // 停了 0.5 秒才存（拖移中不每一步都寫檔；Qt 版也是）；也記進 `conf`，換螢幕再換回來時照它
            let keep = |id: &str, f: Fit, scale: f64| {
                let lg = |v: i64| (v as f64 / scale).round() as i64;
                let (at, w) = (f.moved.map(|(x, y)| (lg(x), lg(y))), f.width.map(lg));
                if let Some(save) = &save {
                    save(id, at, w);
                }
                let mut c = conf.borrow_mut();
                if let Some(at) = at {
                    c.0.positions.insert(id.to_string(), at);
                }
                if let Some(w) = w {
                    c.0.widths.insert(id.to_string(), w);
                }
            };
            // 換了螢幕，而且不是你拖過去的（記住的螢幕拔掉了、接回來了，或從選單選的）：照那個螢幕自己記的位置與寬度
            // （Qt 版 `Overlay.remembered`）；拖完還沒存的那一筆先替原本的螢幕存好
            if let Some(old) = last_mon.as_ref().filter(|_| last_mon != mon_id && !by_user) {
                if dirty.take().is_some() {
                    keep(old, f, last_scale.unwrap_or(scale));
                }
                f = Fit::default();
                fit.set(f);
                (restored, last, last_w) = (false, None, None);
                hopped = Some(std::time::Instant::now());
                println!("換到螢幕（不是拖的）：{}", mon_id.as_deref().unwrap_or("—"));
            }
            last_mon.clone_from(&mon_id);
            // 縮放變了（拖到 DPI 不同的螢幕）：視窗的大小是系統照比例換的，不是你拉的；記的寬度照比例換算
            if let Some(old) = last_scale
                && (old - scale).abs() > 1e-6
            {
                if dirty.is_none()
                    && hopped.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1500))
                {
                    // 剛換了螢幕，縮放跟著變：記住的是邏輯像素，照新的縮放重算
                    f = Fit::default();
                    restored = false;
                } else {
                    f.width = f.width.map(|w| (w as f64 * scale / old).round() as i64);
                }
                fit.set(f);
                last_w = None;
                println!("縮放：{old} → {scale}");
            }
            last_scale = Some(scale);
            // 第一次（與換了螢幕）：照設定裡這個螢幕記住的位置與寬度（邏輯像素 → 螢幕像素）
            if !restored {
                restored = true;
                if let Some(id) = &mon_id
                    && f == Fit::default()
                {
                    let sc = |v: i64| (v as f64 * scale).round() as i64;
                    f.moved = layout.positions.get(id).map(|(x, y)| (sc(*x), sc(*y)));
                    f.width = layout.widths.get(id).map(|w| sc(*w));
                    if f != Fit::default() {
                        fit.set(f);
                        println!("照記住的擺：位置 {:?}、寬度 {:?}", f.moved, f.width);
                    }
                }
            }
            let w_now = i64::from(ui.window().size().width);
            if by_user
                && let Some(lw) = last_w
                && lw != w_now
                && let Some((ax, ay, _, _)) = area_of()
            {
                f.width = Some(w_now);
                f.moved = Some((now.0 - ax, now.1 - ay));
                fit.set(f);
                dirty = Some(std::time::Instant::now());
                println!("拉寬度：{w_now}");
            } else if by_user
                && let Some(l) = last
                && l != now
                && let Some((ax, ay, _, _)) = area_of()
            {
                f.moved = Some((now.0 - ax, now.1 - ay));
                fit.set(f);
                dirty = Some(std::time::Instant::now());
                println!("拖移到：({}, {})", now.0, now.1);
            }
            if dirty.is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(500))
                && let Some(id) = &mon_id
            {
                dirty = None;
                keep(id, f, scale);
            }
            // 拖移中只記錄、不重擺（放手後才照視窗中心所在的螢幕擺好）
            if dragging() {
                last = Some(now);
                last_w = Some(w_now);
                return;
            }
            if let Some((r, _)) = fit_overlay(&ui, &layout, main_px, f.moved, f.width) {
                last = Some((r.x, r.y));
                last_w = Some(r.w);
                if !told {
                    told = true;
                    println!(
                        "視窗：({}, {}) {}x{}（{}）",
                        r.x, r.y, r.w, r.h, layout.anchor
                    );
                }
            }
        },
    );
    t
}

/// 互動模式的 Ctrl＋←／→：窄／寬一格（40 px×縮放；最窄 200 px×縮放），中心不動（Qt 版 `step_width`）。
#[cfg(windows)]
/// `monitor`：放在哪個螢幕（`[overlay.layout] monitor`；None＝主螢幕）。
pub fn step_overlay_width(ui: &LyricsView, fit: &Cell<Fit>, step: i64, monitor: Option<&str>) {
    let Some((x, y, w, h)) = karastella_shell::screen::work_area_for(monitor) else {
        return;
    };
    let scale = f64::from(ui.window().scale_factor());
    let sc = |v: i64| (v as f64 * scale).round() as i64;
    let (pos, size) = (ui.window().position(), ui.window().size());
    let now = karastella_view::place::Rect {
        x: i64::from(pos.x),
        y: i64::from(pos.y),
        w: i64::from(size.width),
        h: i64::from(size.height),
    };
    let area = karastella_view::place::Rect { x, y, w, h };
    if let Some((nw, moved)) = karastella_view::place::step_width(
        now,
        area,
        step,
        sc(karastella_view::place::WIDTH_MIN_PX),
        sc(karastella_view::place::WIDTH_STEP_PX),
    ) {
        fit.set(Fit {
            moved: Some(moved),
            width: Some(nw),
        });
        STEPPED.with(|c| c.set(true));
        println!("寬度：{nw}");
    }
}

/// 視窗樣式第一次的大小與最小（邏輯像素；Qt 版 `WINDOW_FIRST_W/H`、`WINDOW_MIN_W/H`）。
pub const WINDOW_FIRST: (i64, i64) = (900, 220);
pub const WINDOW_MIN: (i64, i64) = (320, 120);

/// 視窗樣式（Qt 版 `_place_window`、`_remember_window`）：照螢幕記住的位置與大小擺（介面狀態檔的 `lyrics_window`，
/// 依螢幕的識別，邏輯像素、相對可用範圍）；沒記過就在那個螢幕置中 900×220。你移動或縮放後停 0.5 秒寫回（`cfg` 有給時）。
/// 拖到別的螢幕：那個螢幕記成要顯示的（`conf` 的 `monitor`，`save` 存）；螢幕接上、拔掉或換大小時系統搬的不記，等範圍定下來
/// 再照要顯示的那個螢幕記住的擺。回傳的計時器要留著。
#[cfg(windows)]
pub fn keep_window_placed(
    ui: &LyricsView,
    cfg: Option<Rc<karastella_core::sandbox::ConfigDir>>,
    conf: Rc<RefCell<(karastella_view::place::Layout, f64)>>,
    save: Option<SavePlace>,
) -> slint::Timer {
    use karastella_core::settings::files;
    use serde_json::{Value as Json, json};
    let weak = ui.as_weak();
    let mut placed: Option<(i64, i64, i64, i64)> = None;
    let mut dirty: Option<std::time::Instant> = None;
    // 上一次看到的螢幕（識別與可用範圍）：不同了就是接上、拔掉或換大小
    let mut screens: Vec<(String, (i64, i64, i64, i64))> = Vec::new();
    let mut settling: Option<std::time::Instant> = None;
    // 拖到別的螢幕、還沒寫進設定：原本要顯示的螢幕
    let mut hop: Option<Option<String>> = None;
    // 上一次照哪個螢幕擺的
    let mut on: Option<String> = None;
    let t = slint::Timer::default();
    t.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let seen: Vec<_> = karastella_shell::screen::monitors()
                .iter()
                .map(|m| (m.id(), m.work))
                .collect();
            if seen != screens {
                if !screens.is_empty() {
                    settling = Some(std::time::Instant::now());
                    dirty = None;
                    // 剛才那一次換螢幕是系統搬的：要顯示的螢幕照原本的
                    if let Some(was) = hop.take() {
                        conf.borrow_mut().0.monitor = was;
                    }
                }
                screens = seen;
            }
            if let Some(t) = settling {
                if t.elapsed() < std::time::Duration::from_millis(500) {
                    return;
                }
                settling = None;
                placed = None;
            }
            let monitor = conf.borrow().0.monitor.clone();
            let Some(mon) = karastella_shell::screen::monitor_for(monitor.as_deref()) else {
                return;
            };
            // 從設定換了螢幕（不是拖過去的）：到那個螢幕、照它自己記的擺
            let id = mon.id();
            if on.as_deref().is_some_and(|o| o != id) && hop.is_none() {
                placed = None;
                dirty = None;
            }
            on = Some(id);
            let (ax, ay, aw, ah) = mon.work;
            let scale = f64::from(ui.window().scale_factor());
            let ph = |v: i64| (v as f64 * scale).round() as i64;
            let lg = |v: i64| (v as f64 / scale).round() as i64;
            let win = ui.window();
            let (p, s) = (win.position(), win.size());
            let now = (
                i64::from(p.x),
                i64::from(p.y),
                i64::from(s.width),
                i64::from(s.height),
            );
            match placed {
                None => {
                    // 第一次：照記住的，沒有就置中
                    let got = cfg.as_ref().and_then(|c| {
                        let st = files::load_ui_state(c, std::time::SystemTime::now()).state;
                        let lw = st.get("lyrics_window")?;
                        if lw.get("v")?.as_i64()? != 1 {
                            return None;
                        }
                        let v = lw.get("screens")?.get(mon.id())?.as_array()?;
                        let n: Vec<i64> = v.iter().filter_map(Json::as_i64).collect();
                        (n.len() == 4).then(|| (n[0], n[1], n[2], n[3]))
                    });
                    let r = match got {
                        Some((x, y, w, h)) => (
                            ax + ph(x),
                            ay + ph(y),
                            ph(w.max(WINDOW_MIN.0)),
                            ph(h.max(WINDOW_MIN.1)),
                        ),
                        None => {
                            let (w, h) = (
                                ph(WINDOW_FIRST.0).min(aw - ph(40)),
                                ph(WINDOW_FIRST.1).min(ah - ph(40)),
                            );
                            (ax + (aw - w) / 2, ay + (ah - h) / 2, w, h)
                        }
                    };
                    // 整個在可用範圍裡
                    let w = r.2.min(aw);
                    let h = r.3.min(ah);
                    let x = r.0.clamp(ax, ax + aw - w);
                    let y = r.1.clamp(ay, ay + ah - h);
                    win.set_position(slint::PhysicalPosition::new(x as i32, y as i32));
                    win.set_size(slint::PhysicalSize::new(w as u32, h as u32));
                    placed = Some((x, y, w, h));
                    println!(
                        "視窗樣式：({x}, {y}) {w}x{h}{}",
                        if got.is_some() {
                            "（照記住的）"
                        } else {
                            ""
                        }
                    );
                }
                Some(last) if last != now => {
                    placed = Some(now);
                    // 不在任何螢幕上（縮到最小）：不是你放的地方，不記
                    if let Some(m) =
                        karastella_shell::screen::monitor_at(now.0 + now.2 / 2, now.1 + now.3 / 2)
                    {
                        dirty = Some(std::time::Instant::now());
                        if m.id() != mon.id() {
                            if hop.is_none() {
                                hop = Some(monitor.clone());
                            }
                            conf.borrow_mut().0.monitor = Some(m.id());
                            // 位置下一輪照新的螢幕換算
                            return;
                        }
                    }
                }
                _ => {}
            }
            if dirty.is_some_and(|d| d.elapsed() >= std::time::Duration::from_millis(500))
                && let Some(c) = &cfg
            {
                dirty = None;
                if hop.take().is_some() {
                    println!("換到螢幕：{}", mon.id());
                    if let Some(save) = &save {
                        save(&mon.id(), None, None);
                    }
                }
                let mut st = files::load_ui_state(c, std::time::SystemTime::now()).state;
                // 看不懂的寫法整個換掉；看得懂的只換自己的欄位
                if st
                    .get("lyrics_window")
                    .is_some_and(|v| v.get("v").and_then(Json::as_i64) != Some(1))
                {
                    st.remove("lyrics_window");
                }
                let mut screens = st
                    .get("lyrics_window")
                    .and_then(|v| v.get("screens"))
                    .and_then(Json::as_object)
                    .cloned()
                    .unwrap_or_default();
                let v = json!([lg(now.0 - ax), lg(now.1 - ay), lg(now.2), lg(now.3)]);
                screens.insert(mon.id(), v.clone());
                files::merge_into(
                    &mut st,
                    "lyrics_window",
                    json!({"v": 1, "screens": screens}),
                );
                match files::save_ui_state(c, &st) {
                    Ok(()) => println!("記住了視窗樣式：{} {v}", mon.id()),
                    Err(e) => println!("視窗的位置沒存（{e:?}）"),
                }
            }
        },
    );
    t
}

/// 主歌詞的字級（像素；照角色樣式與字級設定）。
pub fn main_font_px(layer: Option<&karastella_core::settings::Layer>) -> f64 {
    let look = look_for(layer);
    karastella_view::style::row_style(
        &look.roles,
        "main",
        look.scale_percent,
        &look.unsung,
        &look.sung,
    )
    .body
    .px
}

/// 把 `[overlay.layout]` 的行距與排法交給畫面。
pub fn apply_layout(ui: &dyn LyricsSurface, layout: &karastella_view::place::Layout) {
    ui.set_line_spacing(layout.line_spacing as f32);
    ui.set_align_bottom(layout.align_bottom());
}

/// 執行平台（給 [`FontTable::new`] 選表情符號字型；寫法照 Qt 版的 `sys.platform`）。
pub const PLATFORM: &str = if cfg!(target_os = "windows") {
    "win32"
} else if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};

/// 查字型有沒有某個字（字型檔的字元對照表；每個字型只載入一次）。用的是那個字型的預設字重。
#[derive(Default)]
pub struct Glyphs {
    loaded: std::collections::HashMap<
        String,
        Option<(
            slint::fontique_012::fontique::Blob<u8>,
            slint::fontique_012::fontique::CharmapIndex,
        )>,
    >,
}

impl Glyphs {
    pub fn has(&mut self, family: &str, ch: char) -> bool {
        let entry = self.loaded.entry(family.to_string()).or_insert_with(|| {
            let mut c = slint::fontique_012::shared_collection();
            let fam = c.family_by_name(family)?;
            let font = fam.default_font()?;
            Some((font.load(None)?, font.charmap_index()))
        });
        let Some((blob, idx)) = entry else {
            return false;
        };
        idx.charmap(blob.data())
            .is_some_and(|m| m.map(ch).is_some())
    }
}

/// 量字：字型家族名 → 那個字型家族預設字型的度量（Slint 字型集合裡的字型檔；只載入一次）。
/// 量不出來的字（字型裡沒有、字型家族找不到）照估算：全形（中日韓）1 個字高、其他 0.55。
#[derive(Default)]
pub struct Measurer {
    loaded: std::collections::HashMap<(String, u16), Option<karastella_view::measure::Metrics>>,
}

impl Measurer {
    /// （字型家族, 字重）的度量：照字重挑字型家族裡最接近的字型檔（和畫面照 `font-weight` 挑的同一套規則，fontique 的
    /// `match_index`）。字重 0＝字型家族的預設字型（上下緣只看字型家族）。一律量預設字型檔的話，
    /// 畫的是粗體時，比例字的格子會比字窄。
    fn metrics(
        &mut self,
        family: &str,
        weight: u16,
    ) -> Option<&mut karastella_view::measure::Metrics> {
        let name = if family.is_empty() {
            default_family().to_string()
        } else {
            family.to_string()
        };
        self.loaded
            .entry((name.clone(), weight))
            .or_insert_with(|| {
                use slint::fontique_012::fontique::{FontStyle, FontWeight, FontWidth};
                let mut c = slint::fontique_012::shared_collection();
                let fam = c.family_by_name(&name)?;
                let font = if weight == 0 {
                    fam.default_font()?
                } else {
                    fam.match_font(
                        FontWidth::NORMAL,
                        FontStyle::Normal,
                        FontWeight::new(f32::from(weight)),
                        false,
                    )?
                };
                // 和字型集合共用同一份，不複製
                let (data, _) = font.load(None)?.into_raw_parts();
                let m = karastella_view::measure::Metrics::new(data, font.index())?;
                // 可變字型照字重量（畫面照 font-weight 畫的是那個字重的實例；靜態字型不變）
                Some(if weight == 0 {
                    m
                } else {
                    m.with_weight(f32::from(weight))
                })
            })
            .as_mut()
    }

    /// 一段字的寬（像素）。
    pub fn text_width(
        &mut self,
        family: &str,
        weight: u16,
        text: &str,
        px: f64,
        spacing: f64,
    ) -> f64 {
        let est = estimate_em;
        match self.metrics(family, weight) {
            Some(m) => {
                let mut w = 0.0;
                let mut n = 0usize;
                let mut prev: Option<char> = None;
                for ch in text.chars() {
                    w += m.advance(ch).unwrap_or_else(|| est(ch)) * px;
                    // 段內相鄰兩字的成對字距（畫面每段各自畫，段內有字距調整、段與段之間沒有）
                    if let Some(p) = prev {
                        w += m.kern(p, ch) * px;
                    }
                    prev = Some(ch);
                    n += 1;
                }
                w + spacing * n as f64
            }
            None => text.chars().map(|c| est(c) * px + spacing).sum(),
        }
    }
}

impl Measure for Measurer {
    fn width(&mut self, family: &str, weight: u16, text: &str, px: f64, spacing: f64) -> f64 {
        self.text_width(family, weight, text, px, spacing)
    }
    fn vertical(&mut self, family: &str) -> (f64, f64, f64) {
        self.metrics(family, 0)
            .map_or((0.88, 0.12, 0.88), |m| (m.ascent, m.descent, m.hhea_ascent))
    }
}

/// 這個角色會不會掃光（Qt 版 `LyricsView.qml` 的 `roleWipe`）：下一句、羅馬字、翻譯、提示不掃。
fn role_wipes(role: &str) -> bool {
    matches!(role, "main" | "simultaneous" | "reading")
}

/// ルビ各段的掃光時間：段自己寫了的照用；沒寫的照字數平分單位的 [start, end)；不掃光的角色一律不掃。
fn ruby_segs(
    segs: &[(&str, Option<i64>, Option<i64>)],
    start: Option<i64>,
    end: Option<i64>,
    wipes: bool,
) -> Vec<WSeg> {
    let total: usize = segs.iter().map(|(t, _, _)| t.chars().count()).sum();
    let mut done = 0usize;
    segs.iter()
        .map(|(text, s, e)| {
            let n = text.chars().count();
            let share = |k: usize| match (start, end) {
                (Some(a), Some(b)) if total > 0 => Some(a + (b - a) * k as i64 / total as i64),
                _ => None,
            };
            let (gs, ge) = (s.or(share(done)), e.or(share(done + n)));
            done += n;
            let f = |v: Option<i64>| v.filter(|_| wipes).map_or(NEVER, |v| v as f32);
            WSeg {
                text: (*text).into(),
                family: Default::default(),
                x: 0.0,
                w: 0.0,
                dy: 0.0,
                start: f(gs),
                end: f(ge),
                fade: 1.0,
            }
        })
        .collect()
}

/// 這首有ルビ時，這個角色每一列都預留ルビ那一條（Qt 版的 `rubyRoles`）。
fn role_keeps_ruby_band(role: &str) -> bool {
    matches!(role, "main" | "next" | "simultaneous" | "hint")
}

/// 估算的字寬（em）：全形（中日韓與全形符號）1 個字高、其他 0.55（量不出來時、單元測試用）。
pub fn estimate_em(ch: char) -> f64 {
    let u = ch as u32;
    if (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u)
    {
        1.0
    } else {
        0.55
    }
}

/// 量字的介面：字寬與上下緣（Rust 版用 [`Measurer`]；單元測試用 [`Estimate`]）。
pub trait Measure {
    /// 一段字的寬（像素）。
    fn width(&mut self, family: &str, weight: u16, text: &str, px: f64, spacing: f64) -> f64;
    /// （上緣, 下緣, Slint 放基線的高度），em。
    fn vertical(&mut self, family: &str) -> (f64, f64, f64);
}

/// 估算（量不出來時、單元測試）：字寬照 [`estimate_em`]，上下緣一律 0.88／0.12（基線不必挪）。
pub struct Estimate;

impl Measure for Estimate {
    fn width(&mut self, _family: &str, _weight: u16, text: &str, px: f64, spacing: f64) -> f64 {
        text.chars().map(|c| estimate_em(c) * px + spacing).sum()
    }
    fn vertical(&mut self, _family: &str) -> (f64, f64, f64) {
        (0.88, 0.12, 0.88)
    }
}

/// 同 [`rows_measured`]，用估算（[`Estimate`]）。
pub fn rows_of(scene: &Scene, look: &Look, fonts: &FontTable) -> Vec<WRow> {
    rows_measured(scene, look, fonts, &mut Estimate)
}

/// `look`：設定 `[overlay]` 的外觀（[`karastella_view::look::look`]）；`fonts`：字型表；`width`：量字（字型家族、文字、字級、字距 → 寬）。
pub fn rows_measured(
    scene: &Scene,
    look: &Look,
    fonts: &FontTable,
    m: &mut dyn Measure,
) -> Vec<WRow> {
    let mut rows: Vec<WRow> = scene
        .rows
        .iter()
        .map(|r| {
            let wipes = role_wipes(r.role);
            let st = karastella_view::style::row_style(
                &look.roles,
                r.role,
                look.scale_percent,
                &look.unsung,
                &look.sung,
            );
            // 量好每個單位的寬與每段讀音的位置（karastella-view::ruby::place_row；Qt 版 layoutRuby）
            let geo = karastella_view::ruby::place_row(
                r,
                (st.body.px, st.body.spacing, st.body.weight as u16),
                (st.ruby.px, st.ruby.spacing, st.ruby.weight as u16),
                &|u| look.units.scale(u),
                &mut |f, t, px, sp, wt| Some(m.width(&family_of(fonts, f), wt, t, px, sp)),
            );
            // 列高：各段字型的上緣最大＋下緣最大，各段的基線對齊（Qt 版 alignBaselines）；ルビ那一條是預設字型在ルビ字級的高
            // （Qt 版 rubyProbe 沒指定字型）
            let mut asc: f64 = 0.0;
            let mut desc: f64 = 0.0;
            for u in &r.units {
                for run in &u.runs {
                    let (a, d, _) = m.vertical(&family_of(fonts, run.font));
                    asc = asc.max(a * st.body.px);
                    desc = desc.max(d * st.body.px);
                }
            }
            let (ra, rd, _) = m.vertical("");
            let ruby_h = (ra + rd) * st.ruby.px;
            let mut rsegs: Vec<WSeg> = Vec::new();
            // 這一行自己的時間範圍（不掃光的列照它平移）
            let t0 = r.units.iter().filter_map(|u| u.start.or(u.end)).min();
            let t1 = r.units.iter().filter_map(|u| u.end.or(u.start)).max();
            let n = r.units.len();
            let mut units = Vec::with_capacity(n);
            let mut prev_end: Option<i64> = None;
            for (i, u) in r.units.iter().enumerate() {
                let next_start = r.units.get(i + 1).and_then(|x| x.start);
                let start = u.start.or(prev_end);
                let end = u.end.or(next_start).or(start.map(|s| s + 300));
                prev_end = end;
                let text: String = u.runs.iter().map(|x| x.text.as_str()).collect();
                // 標成伴唱、強調的字：自己的字級、濃度、下面的線（PV-570）。基線照這一列的，這一列的高度不變
                let k = look.units.scale(u);
                let px = st.body.px * k;
                let fade = look.units.opacity(u) as f32;
                let lined = |x: Option<&karastella_core::display::Unit>| {
                    look.units.line && x.is_some_and(|x| x.emphasis)
                };
                let outline = if st.body.outline.is_empty() {
                    0.0
                } else {
                    st.body.outline_w as f32
                };
                let (line_y, line_h) = if lined(Some(u)) {
                    use karastella_view::look::{LINE_DROP, LINE_THICK};
                    (
                        (asc + st.body.px * LINE_DROP).round() as f32,
                        (st.body.px * LINE_THICK).round().max(1.0) as f32,
                    )
                } else {
                    (0.0, 0.0)
                };
                let runs: Vec<WRun> = u
                    .runs
                    .iter()
                    .map(|x| {
                        let family = family_of(fonts, x.font);
                        let (_, _, sa) = m.vertical(&family);
                        WRun {
                            text: x.text.as_str().into(),
                            dy: (asc - sa * px) as f32,
                            family,
                        }
                    })
                    .collect();
                // ルビ的各段：沒寫時間的照字數平分這個單位的時間；這個角色不掃光時永遠不掃
                let segs: Vec<(&str, Option<i64>, Option<i64>)> = u
                    .ruby
                    .iter()
                    .flat_map(|rb| rb.segs.iter().map(|g| (g.text.as_str(), g.start, g.end)))
                    .collect();
                let fams: Vec<slint::SharedString> = u
                    .ruby
                    .iter()
                    .flat_map(|rb| {
                        let f = rb
                            .runs
                            .first()
                            .map_or_else(default_family, |x| family_of(fonts, x.font));
                        rb.segs.iter().map(move |_| f.clone())
                    })
                    .collect();
                for (mut g, f) in ruby_segs(&segs, start, end, wipes).into_iter().zip(fams) {
                    // 基線照 Qt（字型的 win 上緣；Slint 放在 hhea 上緣）
                    let (a, _, sa) = m.vertical(&f);
                    // 放大的字往上凸，讀音跟著往上同樣的量
                    g.dy = ((a - sa) * st.ruby.px - (k - 1.0).max(0.0) * asc) as f32;
                    g.family = f;
                    g.fade = fade;
                    rsegs.push(g);
                }
                let ruby: String = u
                    .ruby
                    .iter()
                    .flat_map(|rb| rb.segs.iter().map(|s| s.text.as_str()))
                    .collect();
                units.push(WUnit {
                    text: text.into(),
                    runs: Rc::new(slint::VecModel::from(runs)).into(),
                    ruby: ruby.into(),
                    w: geo
                        .as_ref()
                        .and_then(|g| g.unit_widths.get(i).copied().flatten())
                        .map_or(0.0, |w| w as f32),
                    start: start.filter(|_| wipes).map_or(NEVER, |v| v as f32),
                    end: end.filter(|_| wipes).map_or(NEVER, |v| v as f32),
                    size: px as f32,
                    gap: (st.body.spacing * k) as f32,
                    fade,
                    line_y,
                    line_h,
                    // 相鄰兩個單位的線接在一起：中間不畫外框的邊
                    line_l: if i > 0 && lined(r.units.get(i - 1)) {
                        0.0
                    } else {
                        outline
                    },
                    line_r: if lined(r.units.get(i + 1)) {
                        0.0
                    } else {
                        outline
                    },
                });
            }
            // 各段讀音的位置與寬（量不出來時照字數估）
            let mut extent = 0.0f32;
            for (k, g) in rsegs.iter_mut().enumerate() {
                if let Some((x, w)) = geo.as_ref().and_then(|g| g.segs.get(k)) {
                    g.x = *x as f32;
                    g.w = *w as f32;
                }
                extent = extent.max(g.x + g.w);
            }
            if let Some(g) = &geo {
                extent = extent.max(g.extent as f32);
            }
            // 製作資訊名牌：資訊行換成一列名牌，原文的字不畫
            let credits: Vec<WCredit> = r.credits.iter().map(|c| credit_of(c, fonts)).collect();
            if !credits.is_empty() {
                units.clear();
                rsegs.clear();
            }
            WRow {
                credits: Rc::new(slint::VecModel::from(credits)).into(),
                credit_caption: look.credit_caption,
                // 字幕式的膠囊色：這一列的已唱色（跟著樣式包）
                credit_tone: color(&st.body.sung),
                body_h: (asc + desc) as f32,
                ruby_h: ruby_h as f32,
                rsegs: Rc::new(slint::VecModel::from(rsegs)).into(),
                ruby_extent: extent,
                units: Rc::new(slint::VecModel::from(units)).into(),
                size: st.body.px as f32,
                weight: st.body.weight as i32,
                spacing: st.body.spacing as f32,
                ruby_size: st.ruby.px as f32,
                ruby_weight: st.ruby.weight as i32,
                color: color(&st.body.color),
                // 這一句的已唱色：演唱者的顏色或合唱色（核心給的；singer-display §4 V-1）
                sung: color(r.sung.as_deref().unwrap_or(&st.body.sung)),
                ruby_color: color(&st.ruby.color),
                ruby_sung: color(r.sung.as_deref().unwrap_or(&st.ruby.sung)),
                plates: slint::ModelRc::default(),
                gutter: 0.0,
                pgap: 0.0,
                ruby_outline: color(&st.ruby.outline),
                ruby_outlined: !st.ruby.outline.is_empty() && st.ruby.outline_w > 0.0,
                ruby_outline_w: st.ruby.outline_w as f32,
                ruby_shadow: color(&st.ruby.shadow),
                ruby_shadowed: !st.ruby.shadow.is_empty(),
                ruby_shadow_dx: st.ruby.shadow_dx as f32,
                ruby_shadow_dy: st.ruby.shadow_dy as f32,
                outline: color(&st.body.outline),
                outlined: !st.body.outline.is_empty() && st.body.outline_w > 0.0,
                outline_w: st.body.outline_w as f32,
                shadow: color(&st.body.shadow),
                shadowed: !st.body.shadow.is_empty(),
                shadow_dx: st.body.shadow_dx as f32,
                shadow_dy: st.body.shadow_dy as f32,
                // 下一句淡一點（Qt 版 0.75）
                opacity: if r.role == "next" { 0.75 } else { 1.0 },
                ruby_band: scene.reserve.ruby > 0 && role_keeps_ruby_band(r.role),
                wipes,
                t0: t0.map_or(NEVER, |v| v as f32),
                t1: t1.map_or(NEVER, |v| v as f32),
                // 0＝靠左、1＝置中、2＝靠右
                halign: match look.align.of_row(r.alt) {
                    Align::Left => 0,
                    Align::Right => 2,
                    _ => 1,
                },
            }
        })
        .collect();
    place_plates(scene, look, fonts, &mut rows, m);
    rows
}

/// 一個名牌：（名字, 顏色, 寬, 高, 字級, 字型家族）。
/// （名字, 顏色, 寬, 高, 字級, 字型家族, 讀音的分段：（文字, 讀音, 起點, 寬）與讀音的字級）
type PlateBox = (
    String,
    String,
    f64,
    f64,
    f64,
    String,
    Option<(Vec<(String, String, f64, f64)>, f64)>,
);

/// 名牌（singer-display §3.1、§4 V-4；Qt 版 WipeLine 的 measurePlates）：一位時字級是這一列的 0.6 倍、高是字高的 0.9；
/// 兩位以上上下疊（一欄最多兩個、往右加），字級 0.4 倍。名牌區照同一頁最寬的那一句，主歌詞、下一句、同時歌詞、讀音列都留
/// （歌詞的開頭對齊），翻譯、羅馬字、提示不留；名牌到歌詞的間隔是主歌詞字級的 0.25 倍。名字用深色字（挖空做不到，PV-172）。
fn place_plates(
    scene: &Scene,
    look: &Look,
    fonts: &FontTable,
    rows: &mut [WRow],
    m: &mut dyn Measure,
) {
    // 「演唱者名牌」角色：一位時字級＝這個角色的大小，兩位以上 0.67 倍；字重照它；
    // 字型照名字的文字系統（核心給的分段）
    let sg = karastella_view::style::row_style(
        &look.roles,
        "singer",
        look.scale_percent,
        &look.unsung,
        &look.sung,
    )
    .body;
    // 每一列的名牌：（名字, 顏色, 寬, 高, 字級, 字型家族）與整組要多寬
    let mut laid: Vec<(Vec<PlateBox>, f64)> = Vec::with_capacity(rows.len());
    for (r, w) in scene.rows.iter().zip(rows.iter()) {
        let n = r.plates.len();
        let fs = if n > 1 { sg.px * 0.67 } else { sg.px };
        let h = if n > 1 {
            ((f64::from(w.body_h) - 2.0) / 2.0).round()
        } else {
            (f64::from(w.body_h) * 0.9).round()
        };
        let items: Vec<PlateBox> = r
            .plates
            .iter()
            .map(|p| {
                let family = p
                    .runs
                    .first()
                    .map_or_else(default_family, |x| family_of(fonts, x.font));
                let tw = m.width(&family, sg.weight as u16, &p.name, fs, 0.0);
                // 名字的讀音畫在名牌裡（singer-display §3.7）：名牌往上長高一截放讀音，
                // 名字照原來的大小；讀音是名字的「讀音大小」倍（預設 0.55，0＝不顯示）。每一段的寬取名字與讀音較寬的，名牌照各段加起來的寬
                if look.plate_ruby_scale > 0.0 && !p.ruby.is_empty() {
                    let (nfs, rfs) = (fs, fs * look.plate_ruby_scale);
                    let mut x = nfs * 0.4;
                    let mut segs = Vec::new();
                    for s in &p.ruby {
                        let bw = m.width(&family, sg.weight as u16, &s.text, nfs, 0.0);
                        let rw =
                            s.rt.as_deref()
                                .map_or(0.0, |r| m.width(&family, sg.weight as u16, r, rfs, 0.0));
                        let sw = bw.max(rw).ceil();
                        segs.push((s.text.clone(), s.rt.clone().unwrap_or_default(), x, sw));
                        x += sw;
                    }
                    return (
                        p.name.clone(),
                        p.color.clone(),
                        (x + nfs * 0.4).ceil(),
                        h + plate_ruby_band(rfs).1,
                        nfs,
                        family.to_string(),
                        Some((segs, rfs)),
                    );
                }
                (
                    p.name.clone(),
                    p.color.clone(),
                    (tw + fs * 0.8).ceil(),
                    h,
                    fs,
                    family.to_string(),
                    None,
                )
            })
            .collect();
        let need: f64 = items
            .chunks(2)
            .map(|c| c.iter().map(|x| x.2).fold(0.0, f64::max))
            .enumerate()
            .map(|(i, w)| w + if i > 0 { 4.0 } else { 0.0 })
            .sum();
        laid.push((items, need));
    }
    // 名牌區照「這一句自己」的名牌留（PV-435）：原本同一頁一樣寬（照最寬的那一句），
    // 沒有名牌的句子也被推開，換頁時寬度一變歌詞就跳回去；現在一句從出現到唱完位置都不變，沒有名牌的句子不留。
    // 同一句的各列（主歌詞或下一句、讀音列）照同一句的名牌對齊（列的 `line`）。
    let mut own: Vec<(karastella_core::ir::Id, f64)> = Vec::new();
    for (r, (_, need)) in scene.rows.iter().zip(&laid) {
        if *need > 0.0 {
            match own.iter_mut().find(|(l, _)| *l == r.line) {
                Some((_, g)) => *g = g.max(*need),
                None => own.push((r.line, *need)),
            }
        }
    }
    if own.is_empty() {
        return;
    }
    let main_px = karastella_view::style::row_style(
        &look.roles,
        "main",
        look.scale_percent,
        &look.unsung,
        &look.sung,
    )
    .body
    .px;
    let gap = (main_px * 0.25).round();
    // 高對比時名牌照系統色（PV-358）
    let contrast = look.plate_colors.as_ref();
    for ((r, w), (items, need)) in scene.rows.iter().zip(rows.iter_mut()).zip(laid) {
        if !matches!(r.role, "main" | "next" | "simultaneous" | "reading") {
            continue;
        }
        let Some(gutter) = own.iter().find(|(l, _)| *l == r.line).map(|x| x.1) else {
            continue;
        };
        w.gutter = gutter as f32;
        w.pgap = gap as f32;
        let body = f64::from(w.body_h);
        let mut x = gutter - need;
        let mut out = Vec::new();
        for col in items.chunks(2) {
            let cw = col.iter().map(|it| it.2).fold(0.0, f64::max);
            let total = col.iter().map(|it| it.3).sum::<f64>() + 2.0 * (col.len() as f64 - 1.0);
            // 有讀音的名牌往上長高：下緣照沒有讀音時的位置，多出來的往上
            let extra: f64 = col
                .iter()
                .map(|it| it.6.as_ref().map_or(0.0, |r| plate_ruby_band(r.1).1))
                .sum();
            if extra > 0.0 {
                w.ruby_band = true;
            }
            let mut y = (body - (total - extra)) / 2.0 - extra;
            for it in col {
                out.push(WPlate {
                    name: it.0.as_str().into(),
                    family: it.5.as_str().into(),
                    weight: sg.weight as i32,
                    color: color(contrast.map_or(it.1.as_str(), |c| &c.fill)),
                    ink: color(contrast.map_or("#141414", |c| &c.text)),
                    x: x as f32,
                    y: y as f32,
                    w: it.2 as f32,
                    h: it.3 as f32,
                    fs: it.4 as f32,
                    // 「演唱者名牌」角色的陰影（預設沒有；singer-display §3.1、PV-362）
                    shadow: color(&sg.shadow),
                    shadowed: !sg.shadow.is_empty(),
                    sdx: sg.shadow_dx as f32,
                    sdy: sg.shadow_dy as f32,
                    border: color(if let Some(c) = contrast {
                        &c.border
                    } else if sg.outline.is_empty() {
                        "#00000000"
                    } else {
                        &sg.outline
                    }),
                    bw: if contrast.is_some() {
                        1.0
                    } else if sg.outline.is_empty() {
                        0.0
                    } else {
                        sg.outline_w as f32
                    },
                    segs: plate_segs(it),
                    rfs: it.6.as_ref().map_or(0.0, |r| r.1 as f32),
                    // 讀音在上面那一截（上緣先留一點，不貼著名牌的框）、名字在原來的名牌高度裡置中
                    ry: it.6.as_ref().map_or(0.0, |r| plate_ruby_band(r.1).0 as f32),
                    rh: it.6.as_ref().map_or(0.0, |r| plate_ruby_band(r.1).1 as f32),
                    ny: it.6.as_ref().map_or(0.0, |r| {
                        let (pad, rh) = plate_ruby_band(r.1);
                        (pad + rh) as f32
                    }),
                    nh: it.6.as_ref().map_or(it.3, |r| {
                        let (pad, rh) = plate_ruby_band(r.1);
                        it.3 - pad - rh
                    }) as f32,
                });
                y += it.3 + 2.0;
            }
            x += cw + 4.0;
        }
        w.plates = Rc::new(slint::VecModel::from(out)).into();
    }
}

/// 製作資訊名牌的畫面資料：多位用「、」排開；第二層小字是「CV：聲優」或附註。
fn credit_of(c: &karastella_core::display::CreditPlate, fonts: &FontTable) -> WCredit {
    let text = |p: &karastella_core::display::CreditPerson| -> String {
        p.runs.iter().map(|x| x.text.as_str()).collect()
    };
    let name = c.names.iter().map(text).collect::<Vec<_>>().join("、");
    let sub = c
        .names
        .iter()
        .filter_map(|p| {
            if !p.cv.is_empty() {
                Some(format!("CV：{}", p.cv))
            } else if !p.note.is_empty() {
                Some(p.note.clone())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("、");
    let family = c
        .names
        .first()
        .and_then(|p| p.runs.first())
        .map_or_else(default_family, |x| family_of(fonts, x.font));
    WCredit {
        icon: c.icon.into(),
        label: c.label.as_str().into(),
        name: name.into(),
        sub: sub.into(),
        family,
    }
}

/// 名牌名字的分段（讀音畫在名牌裡；沒有讀音時是空的、照整個名字畫）。
fn plate_segs(it: &PlateBox) -> slint::ModelRc<WPSeg> {
    let v: Vec<WPSeg> = it.6.as_ref().map_or_else(Vec::new, |(segs, _)| {
        segs.iter()
            .map(|(t, r, x, w)| WPSeg {
                text: t.as_str().into(),
                rt: r.as_str().into(),
                x: *x as f32,
                w: *w as f32,
            })
            .collect()
    });
    Rc::new(slint::VecModel::from(v)).into()
}

/// 倒數畫在哪一列（Qt 版 `LyricsView.qml` 的 `syncDots`）：固定位置輪替時是要開始唱的那一格（`countdown.cell`）的第一列；
/// 捲動、最上面是前奏或間奏的提示時，是第一個預告（`next`）；其他是最上面那一列。
pub fn countdown_row(scene: &Scene) -> Option<usize> {
    let cd = scene.countdown?;
    if scene.rows.is_empty() {
        return None;
    }
    if let Some(cell) = cd.cell {
        return Some(
            scene
                .rows
                .iter()
                .position(|r| r.cell == Some(cell))
                .unwrap_or(0),
        );
    }
    if scene.rows[0].role == "hint" {
        return Some(
            scene
                .rows
                .iter()
                .skip(1)
                .position(|r| r.role == "next")
                .map_or(0, |i| i + 1),
        );
    }
    Some(0)
}

/// 畫面目前照什麼時間走：從歌詞的 `clock_ms` 在 `anchor`（單調時鐘）這一刻起，照 `rate` 走（`playing` 時）。
#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub clock_ms: f64,
    pub anchor: f64,
    pub playing: bool,
    pub rate: f64,
}

impl Timing {
    pub fn at(&self, now: f64) -> f64 {
        if self.playing {
            self.clock_ms + (now - self.anchor) * self.rate
        } else {
            self.clock_ms
        }
    }
}

/// Slint 的渲染端。時間放在 [`Rc<Cell<Timing>>`]：每一格的 `lyric-time` 僅讀取它，不碰 Presenter（避免重複借用）。
/// 畫歌詞的地方（`LyricsPane` 的屬性）：桌面歌詞的視窗（[`LyricsView`]）與 Studio 主視窗的預覽（`StudioWindow` 的 `pv-*`）。
/// [`SlintHost`] 經它設，兩邊的畫法是同一套。
pub trait LyricsSurface {
    fn set_rows(&self, rows: slint::ModelRc<WRow>);
    fn get_stamp(&self) -> i32;
    fn set_stamp(&self, v: i32);
    fn set_playing(&self, v: bool);
    fn set_message(&self, v: slint::SharedString);
    fn set_message_color(&self, v: slint::Color);
    fn set_message_size(&self, v: f32);
    fn set_message_idle(&self, v: bool);
    fn set_ease(&self, v: bool);
    fn set_window_bg(&self, v: slint::Color);
    fn set_topmost(&self, v: bool);
    fn set_side_left(&self, v: f32);
    fn set_side_right(&self, v: f32);
    fn set_bleed_top(&self, v: f32);
    fn set_bleed_bottom(&self, v: f32);
    fn set_cd_start(&self, v: f32);
    fn set_cd_end(&self, v: f32);
    fn set_cd_row(&self, v: i32);
    fn set_line_spacing(&self, v: f32);
    fn set_align_bottom(&self, v: bool);
    /// 請它重畫（視窗的 request_redraw）
    fn redraw(&self);
}

macro_rules! surface_for {
    ($t:ty, $($trait_fn:ident => $own:ident ( $($ty:ty)? ) $(-> $ret:ty)?),* $(,)?) => {
        impl LyricsSurface for $t {
            fn redraw(&self) {
                slint::ComponentHandle::window(self).request_redraw();
            }
            $(
                fn $trait_fn(&self $(, v: $ty)?) $(-> $ret)? {
                    <$t>::$own(self $(, { let x: $ty = v; x })?)
                }
            )*
        }
    };
}

surface_for!(LyricsView,
    set_rows => set_rows(slint::ModelRc<WRow>),
    get_stamp => get_stamp() -> i32,
    set_stamp => set_stamp(i32),
    set_playing => set_playing(bool),
    set_message => set_message(slint::SharedString),
    set_message_color => set_message_color(slint::Color),
    set_message_size => set_message_size(f32),
    set_message_idle => set_message_idle(bool),
    set_ease => set_ease(bool),
    set_window_bg => set_window_bg(slint::Color),
    set_topmost => set_topmost(bool),
    set_side_left => set_side_left(f32),
    set_side_right => set_side_right(f32),
    set_bleed_top => set_bleed_top(f32),
    set_bleed_bottom => set_bleed_bottom(f32),
    set_cd_start => set_cd_start(f32),
    set_cd_end => set_cd_end(f32),
    set_cd_row => set_cd_row(i32),
    set_line_spacing => set_line_spacing(f32),
    set_align_bottom => set_align_bottom(bool),
);

#[cfg(kt_studio_ui)]
surface_for!(StudioWindow,
    set_rows => set_pv_rows(slint::ModelRc<WRow>),
    get_stamp => get_pv_stamp() -> i32,
    set_stamp => set_pv_stamp(i32),
    set_playing => set_pv_playing(bool),
    set_message => set_pv_message(slint::SharedString),
    set_message_color => set_pv_message_color(slint::Color),
    set_message_size => set_pv_message_size(f32),
    set_message_idle => set_pv_message_idle(bool),
    set_ease => set_pv_ease(bool),
    set_window_bg => set_pv_bg(slint::Color),
    set_topmost => set_pv_topmost(bool),
    set_side_left => set_pv_side_left(f32),
    set_side_right => set_pv_side_right(f32),
    set_bleed_top => set_pv_bleed_top(f32),
    set_bleed_bottom => set_pv_bleed_bottom(f32),
    set_cd_start => set_pv_cd_start(f32),
    set_cd_end => set_pv_cd_end(f32),
    set_cd_row => set_pv_cd_row(i32),
    set_line_spacing => set_pv_line_spacing(f32),
    set_align_bottom => set_pv_align_bottom(bool),
);

/// [`SlintHost`] 畫在哪裡（弱參照，視窗關了就不畫）。
#[derive(Clone)]
pub enum SurfaceRef {
    Lyrics(slint::Weak<LyricsView>),
    #[cfg(kt_studio_ui)]
    Studio(slint::Weak<StudioWindow>),
}

impl SurfaceRef {
    fn upgrade(&self) -> Option<Box<dyn LyricsSurface>> {
        match self {
            Self::Lyrics(w) => w.upgrade().map(|u| Box::new(u) as Box<dyn LyricsSurface>),
            #[cfg(kt_studio_ui)]
            Self::Studio(w) => w.upgrade().map(|u| Box::new(u) as Box<dyn LyricsSurface>),
        }
    }
}

pub struct SlintHost {
    ui: SurfaceRef,
    pub timing: Rc<Cell<Timing>>,
    /// 排在後面的那一頁與換頁的時刻（歌詞的毫秒）。
    pub next: Option<(Scene, i64)>,
    pub switches: u32,
    /// 外觀（字級、配色、角色樣式）；改了下一次換頁或 [`SlintHost::restyle`] 時套用。
    pub look: Look,
    /// 字型表（照設定 `[overlay.script_font_map]` 與裝了的字型）。
    pub fonts: FontTable,
    /// 查缺字用（每個字型只載入一次）。
    glyphs: Glyphs,
    /// 量字（ルビ的排法、單位的寬）。
    pub measurer: Measurer,
    /// 缺字的提示：（那種文字的代號, 字型清單），每種文字只提示一次（Qt 版 `overlay.glyph_missing`）。
    pub glyph_missing: Vec<(&'static str, Vec<String>)>,
    /// 目前畫著的那一頁（換外觀時重畫）。
    shown: Option<Scene>,
    /// 目前那一頁裡會動的時段（歌詞的毫秒；[`motions`]）。
    motions: Vec<(f64, f64)>,
    /// 播放中但畫面上沒有東西在動，先停止逐格重畫（[`SlintHost::rest`]）。
    resting: bool,
}

/// 沒有東西在動的時間至少這麼長才休息；下一個動作（或換頁）前這麼久醒來。歌詞的毫秒，
/// 要比呼叫 [`SlintHost::rest`] 的間隔（15 ms）寬鬆很多，掃光的第一格才不會晚。
const REST_MIN_MS: f64 = 300.0;
const WAKE_AHEAD_MS: f64 = 100.0;

/// 這一頁會跟著時間變的時段：掃光的單位、ルビ、太長的一行平移、倒數的點（lyrics.slint 裡用到 `t` 的地方）。
fn motions(rows: &[WRow], countdown: Option<(f64, f64)>) -> Vec<(f64, f64)> {
    use slint::Model;
    let mut v: Vec<(f64, f64)> = countdown.into_iter().collect();
    for r in rows {
        v.extend(
            r.units
                .iter()
                .map(|u| (u.start, u.end))
                .chain(r.rsegs.iter().map(|g| (g.start, g.end)))
                .chain([(r.t0, r.t1)])
                .filter(|(a, _)| *a < NEVER)
                // 沒有結束時間的（一到就整個換色）：只有開始那一刻
                .map(|(a, b)| (f64::from(a), f64::from(if b < NEVER { b } else { a }))),
        );
    }
    v
}

/// `t` 之後最早什麼時候畫面會動（正在動＝`t`；後面都沒有＝`None`）。
fn next_motion(motions: &[(f64, f64)], t: f64) -> Option<f64> {
    motions
        .iter()
        // 剛結束的多留一小段：最後一格要畫到「掃完」的樣子
        .filter(|(a, b)| a.max(*b) + WAKE_AHEAD_MS >= t)
        .map(|(a, _)| a.max(t))
        .min_by(f64::total_cmp)
}

impl SlintHost {
    pub fn new(ui: &LyricsView, timing: Rc<Cell<Timing>>) -> Self {
        Self::on(SurfaceRef::Lyrics(ui.as_weak()), timing)
    }

    /// 畫在指定的地方（Studio 主視窗的預覽用 `SurfaceRef::Studio`）。
    pub fn on(ui: SurfaceRef, timing: Rc<Cell<Timing>>) -> Self {
        Self {
            ui,
            timing,
            next: None,
            switches: 0,
            look: karastella_view::look::look(None),
            fonts: FontTable::new(&BTreeMap::new(), &installed_families(), PLATFORM),
            glyphs: Glyphs::default(),
            measurer: Measurer::default(),
            glyph_missing: Vec::new(),
            shown: None,
            motions: Vec::new(),
            resting: false,
        }
    }

    /// 播放中、畫面上暫時沒有東西要動（間奏、兩句之間的空檔、整首唱完）：停止逐格重畫，快到下一個動作或換頁時再開始。
    /// 由呼叫端的計時器定時叫（間隔要比 [`WAKE_AHEAD_MS`] 短很多）；不叫的話照舊一直重畫。
    pub fn rest(&mut self, now: f64) {
        let timing = self.timing.get();
        if !timing.playing {
            return;
        }
        let t = timing.at(now);
        let wake = next_motion(&self.motions, t)
            .into_iter()
            .chain(self.next.as_ref().map(|(_, at)| *at as f64))
            .min_by(f64::total_cmp);
        let quiet = wake.map_or(f64::INFINITY, |w| w - t);
        let resting = quiet
            > if self.resting {
                WAKE_AHEAD_MS
            } else {
                REST_MIN_MS
            };
        if resting != self.resting {
            self.resting = resting;
            if let Some(ui) = self.ui.upgrade() {
                ui.set_playing(!resting);
                ui.set_stamp(ui.get_stamp().wrapping_add(1));
            }
        }
    }

    /// 這一頁的字有沒有字型清單裡都沒有的（每種文字第一次缺字時記一筆）。
    fn check_glyphs(&mut self, scene: &Scene) {
        let glyphs = std::cell::RefCell::new(&mut self.glyphs);
        let has = |f: &str, ch: char| glyphs.borrow_mut().has(f, ch);
        for row in &scene.rows {
            for u in &row.units {
                for run in u
                    .runs
                    .iter()
                    .chain(u.ruby.iter().flat_map(|r| r.runs.iter()))
                {
                    if let Some(list) = self.fonts.check(run.font, &run.text, &has) {
                        let code = karastella_view::fonts::code(run.font);
                        if let Ok(mut m) = LACKING.lock() {
                            m.insert(code);
                        }
                        self.glyph_missing.push((code, list));
                    }
                }
            }
        }
    }

    /// 換外觀（設定改了）：字型表照新的設定重建，目前那一頁照新的外觀重畫。
    pub fn restyle(&mut self, look: Look) {
        if let Ok(mut m) = LACKING.lock() {
            m.clear();
        }
        self.fonts = FontTable::with_style(
            &look.script_font_map,
            &installed_families(),
            PLATFORM,
            look.font_style,
        );
        // 字型檔先載入（不然第一次查缺字時在畫面執行緒上載入，那一格會停頓近 0.1 秒）
        for f in [
            Font::Ja,
            Font::ZhHant,
            Font::ZhHans,
            Font::Ko,
            Font::Latin,
            Font::Other,
            Font::Emoji,
        ] {
            for fam in self.fonts.families(f) {
                self.glyphs.has(fam, ' ');
            }
        }
        self.look = look;
        if let Some(scene) = self.shown.take() {
            self.put(&scene);
        }
        // 停住時（播完、暫停）換字型：字的位置照新字型移了，字形卻還是舊的（播放中每一格都重算所以正常）。
        // 讓時間照樣重算一次（frame）並要求整個重畫
        if let Some(ui) = self.ui.upgrade() {
            ui.set_stamp(ui.get_stamp().wrapping_add(1));
            ui.redraw();
        }
    }

    fn put(&mut self, scene: &Scene) {
        self.shown = Some(scene.clone());
        self.check_glyphs(scene);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_message("".into());
            ui.set_ease(self.look.ease);
            ui.set_window_bg(window_background(&self.look));
            ui.set_topmost(self.look.topmost);
            set_bleeds(&*ui, &self.look);
            let rows = rows_measured(scene, &self.look, &self.fonts, &mut self.measurer);
            let countdown = scene.countdown.map(|cd| (cd.start as f64, cd.end as f64));
            self.motions = motions(&rows, countdown);
            ui.set_rows(Rc::new(slint::VecModel::from(rows)).into());
            match (scene.countdown, countdown_row(scene)) {
                (Some(cd), Some(row)) => {
                    ui.set_cd_start(cd.start as f32);
                    ui.set_cd_end(cd.end as f32);
                    ui.set_cd_row(row as i32);
                }
                _ => ui.set_cd_row(-1),
            }
        }
    }

    fn time(&mut self, clock_ms: i64, playing: bool, rate: f64, anchor: f64) {
        self.timing.set(Timing {
            clock_ms: clock_ms as f64,
            anchor,
            playing,
            rate,
        });
        self.resting = false;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_playing(playing);
            ui.set_stamp(ui.get_stamp().wrapping_add(1));
        }
    }

    /// 到了換頁的時刻就換上排在後面的那一頁；換了回傳 true（呼叫端接著叫 `Presenter::page_switched`）。
    pub fn switch_if_due(&mut self, now: f64) -> bool {
        let due = self
            .next
            .as_ref()
            .is_some_and(|(_, at)| self.timing.get().at(now) >= *at as f64);
        if !due {
            return false;
        }
        if let Some((scene, _)) = self.next.take() {
            self.put(&scene);
            self.switches += 1;
        }
        true
    }
}

impl Host<Scene> for SlintHost {
    fn show(&mut self, scene: Scene, clock_ms: i64, playing: bool, rate: f64, anchor: f64) {
        self.next = None;
        self.time(clock_ms, playing, rate, anchor);
        self.put(&scene);
    }
    fn show_message(&mut self, text: &str, idle: bool) {
        self.next = None;
        self.shown = None;
        self.motions.clear();
        // 只有一行文字、沒有東西會動：停止逐格重畫（播放中關掉播放器、換到沒有歌詞的歌時也要停）
        self.timing.set(Timing {
            playing: false,
            ..self.timing.get()
        });
        self.resting = false;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_playing(false);
            ui.set_rows(Rc::new(slint::VecModel::<WRow>::default()).into());
            // 主歌詞的字級與未唱色（照目前的外觀）
            let main = karastella_view::style::row_style(
                &self.look.roles,
                "main",
                self.look.scale_percent,
                &self.look.unsung,
                &self.look.sung,
            );
            ui.set_message_color(color(&main.body.color));
            ui.set_message_size((main.body.px * 0.6) as f32);
            ui.set_message(text.into());
            ui.set_message_idle(idle);
        }
    }
    fn queue_next(
        &mut self,
        scene: Scene,
        at: i64,
        clock_ms: i64,
        playing: bool,
        rate: f64,
        anchor: f64,
    ) {
        self.time(clock_ms, playing, rate, anchor);
        self.next = Some((scene, at));
    }
    fn queue_back(
        &mut self,
        scene: Scene,
        at: i64,
        _clock_ms: i64,
        _playing: bool,
        _rate: f64,
        _anchor: f64,
    ) {
        self.next = Some((scene, at));
    }
    fn sync(&mut self, clock_ms: i64, playing: bool, rate: f64, anchor: f64) {
        self.time(clock_ms, playing, rate, anchor);
    }
}

/// 測試（給了自己的管道名稱）時不開檔案總管：只印出會開哪個資料夾（桌面歌詞一開始設定）。
pub static NO_SHELL_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 共用：Presenter 包成 `Rc<RefCell<…>>` 給 Slint 的回呼。
pub type SharedPresenter =
    Rc<RefCell<karastella_view::present::Presenter<LyricsTimeline, SlintHost>>>;

/// 系統的連按兩下間隔（毫秒；Windows 照使用者的設定，其他平台 500）。歌詞表的「點一下、停一下」用（PV-6）。
#[must_use]
pub fn double_click_ms() -> u32 {
    #[cfg(windows)]
    {
        karastella_shell::msgloop::double_click_ms()
    }
    #[cfg(not(windows))]
    {
        500
    }
}

#[cfg(test)]
mod tests {
    //! 顯示視圖 → Slint 的列（不開視窗）。歌詞是合成的。
    use super::*;
    use karastella_core::display::Options;
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    use karastella_core::project::ReadingDisplay;
    use slint::Model;

    #[test]
    fn a_letter_written_in_front_is_not_part_of_the_name() {
        assert_eq!(plain("&3  1.0×"), "1.0×");
        assert_eq!(plain("&J  First Line"), "First Line");
        assert_eq!(plain("&Open"), "Open");
        assert_eq!(plain("停止(&S)"), "停止");
        assert_eq!(drop_lead("&&  x"), "&&  x");
    }

    #[test]
    fn translated_text_gets_the_product_name() {
        // 產品名稱的佔位 `{app}` 在翻譯的出口代入（docs/design/branding.md）；測試不是官方建置
        assert_eq!(glyph_safe("關於 {app} ▸ 版本"), "關於 Lyric Studio › 版本");
        // 不在字串表裡的句子照原文，佔位一樣代入
        assert_eq!(tc("BrandTest", "", "{app}：{0}"), "Lyric Studio：{0}");
        assert_eq!(tf("BrandTest", "{app}：{0}", &["x"]), "Lyric Studio：x");
    }

    fn display(lrc: &str, countdown: Option<i64>) -> Display {
        let out = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default())
            .expect("A2 讀得了")
            .expect("讀檔");
        let opts = Options {
            reading: ReadingDisplay::Ruby,
            countdown_gap_ms: countdown,
            ..Options::default()
        };
        Display::build(&out.document, &opts)
    }

    /// 測試用的字型表：當作什麼字型都沒裝（全用系統預設）。
    fn no_fonts() -> FontTable {
        FontTable::new(&BTreeMap::new(), &HashSet::new(), "windows")
    }

    const LRC: &str = "@Ruby1=空,そら\n[00:05.00]<00:05.00>青<00:05.40>い<00:05.80>空<00:06.20>\n[00:08.00]<00:08.00>白<00:08.30>い<00:08.60>雲<00:09.00>\n";

    #[test]
    #[cfg(not(target_os = "android"))]
    fn only_the_marked_window_is_built_as_the_overlay() {
        // PV-440：歌詞視窗之外（設定視窗等）照常建，出現在工作列
        assert!(!take_overlay_next());
        overlay_window_next();
        assert!(take_overlay_next());
        assert!(!take_overlay_next());
    }

    /// PV-435：名牌區照這一句自己的名牌；沒有名牌的下一句不替別句留空，
    /// 換頁變成這一句之後也還是不留（位置不跳）。
    #[test]
    fn a_line_without_plates_does_not_reserve_room_for_another_lines_plate() {
        let lrc = "[00:01.00]<00:01.00>青<00:01.50>い<00:02.00>\n\
                   [00:03.00]<00:03.00>白<00:03.50>い<00:04.00>\n\
                   [00:05.00]<00:05.00>赤<00:05.50>い<00:06.00>\n";
        let mut doc = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default())
            .expect("A2 讀得了")
            .expect("讀檔")
            .document;
        let ids: Vec<karastella_core::ir::Id> = (0..2)
            .filter_map(|k| karastella_core::ir::Id::new(800 + k))
            .collect();
        for (id, name) in ids.iter().zip(["甲", "乙"]) {
            doc.singers.push(karastella_core::ir::Singer {
                id: *id,
                name: name.into(),
                reading: None,
                color: None,
                kind: karastella_core::ir::SingerKind::Person,
            });
        }
        let lines = &mut doc.tracks[0].lines;
        lines[0].singers = vec![ids[0]];
        lines[2].singers = vec![ids[1]];
        let d = Display::build(
            &doc,
            &Options {
                singers: Some(karastella_view::shown::singers_from(None)),
                ..Options::default()
            },
        );
        let look = karastella_view::look::look(None);
        let gut = |t: i64| -> Vec<(String, f32)> {
            let s = d.scene_at(t);
            s.rows
                .iter()
                .zip(rows_of(&s, &look, &no_fonts()))
                .map(|(r, w)| (r.role.to_owned(), w.gutter))
                .collect()
        };
        // 第一句有名牌、下一句沒有：下一句不留
        let a = gut(1_500);
        assert_eq!(a.len(), 2, "{a:?}");
        assert!(a[0].1 > 0.0 && a[1].1 == 0.0, "{a:?}");
        // 唱到第二句：它還是不留；有名牌的第三句成了下一句，留它自己的
        let b = gut(3_500);
        assert!(b[0].1 == 0.0 && b[1].1 > 0.0, "{b:?}");
    }

    #[test]
    fn the_next_line_does_not_wipe_and_is_dimmer() {
        let d = display(LRC, None);
        let rows = rows_of(
            &d.scene_at(5_500),
            &karastella_view::look::look(None),
            &no_fonts(),
        );
        let next = rows
            .iter()
            .find(|r| r.opacity < 1.0)
            .expect("有下一句那一列");
        assert_eq!(next.opacity, 0.75);
        assert!(
            next.units
                .iter()
                .all(|u| u.start == NEVER && u.end == NEVER)
        );
        // 目前那一句照常掃；這首有ルビ，兩列都預留ルビ那一條
        assert!(rows[0].units.iter().any(|u| u.start != NEVER));
        assert!(rows.iter().all(|r| r.ruby_band));
    }

    #[test]
    fn your_look_sets_size_and_colours() {
        let d = display(LRC, None);
        let scene = d.scene_at(5_500);
        let plain = rows_of(&scene, &karastella_view::look::look(None), &no_fonts());
        let cfg = karastella_core::settings::parse_global(
            b"[overlay]\nfont_scale = 150\n[overlay.sweep_colors]\nunsung = \"#102030\"\nsung = \"#405060\"\n",
        );
        let mine = rows_of(
            &scene,
            &karastella_view::look::look(cfg.layer.get(&["overlay"])),
            &no_fonts(),
        );
        // 字級 150%；未唱、已唱照設定
        assert_eq!(mine[0].size, plain[0].size * 1.5);
        assert_eq!(mine[0].color, slint::Color::from_rgb_u8(0x10, 0x20, 0x30));
        assert_eq!(mine[0].sung, slint::Color::from_rgb_u8(0x40, 0x50, 0x60));
    }

    #[test]
    fn units_keep_their_times_and_ruby() {
        let d = display(LRC, None);
        let rows = rows_of(
            &d.scene_at(5_500),
            &karastella_view::look::look(None),
            &no_fonts(),
        );
        let main = rows.first().expect("有一列");
        let units: Vec<WUnit> = main.units.iter().collect();
        let texts: Vec<String> = units.iter().map(|u| u.text.to_string()).collect();
        assert_eq!(texts.concat(), "青い空");
        // 時間照原檔；「空」帶ルビ
        assert_eq!(units[0].start, 5000.0);
        assert_eq!(units[0].end, 5400.0);
        let sky = units.iter().find(|u| u.text == "空").expect("有「空」");
        assert_eq!(sky.ruby, "そら");
        assert_eq!(sky.end, 6200.0);
    }

    /// 標成伴唱、強調的字（PV-570）：只有那幾個單位變；這一列的高度不變、基線照舊；讀音跟著淡、跟著往上。
    #[test]
    fn backing_and_emphasis_change_only_their_own_units() {
        let mut doc = read_as(FormatId::A2, LRC.as_bytes(), &ReadOptions::default())
            .expect("A2 讀得了")
            .expect("讀檔")
            .document;
        // 青（伴唱）、い（不標）、空（強調、有ルビ）
        let words = &mut doc.tracks[0].lines[0].words;
        words[0].part = Some(karastella_core::ir::Part::Backing);
        words[2].emphasis = true;
        let opts = Options {
            reading: ReadingDisplay::Ruby,
            ..Options::default()
        };
        let scene = Display::build(&doc, &opts).scene_at(5_500);
        let row = |set: &str| -> WRow {
            let cfg = karastella_core::settings::parse_global(set.as_bytes());
            let look = karastella_view::look::look(cfg.layer.get(&["overlay"]));
            rows_of(&scene, &look, &no_fonts()).remove(0)
        };
        let units = |r: &WRow| -> Vec<WUnit> { r.units.iter().collect() };
        let plain = row("[overlay]\npart_style = \"plain\"\nemphasis_style = \"plain\"\n");
        for u in units(&plain) {
            assert_eq!((u.size, u.fade, u.line_h), (plain.size, 1.0, 0.0));
        }
        // 預設：伴唱淡化、強調下面一條線；大小都不變
        let set = row("");
        let u = units(&set);
        assert!(u[0].fade < 1.0 && u[1].fade == 1.0 && u[2].fade == 1.0);
        assert!(u.iter().all(|x| x.size == set.size));
        assert_eq!((u[0].line_h, u[1].line_h), (0.0, 0.0));
        // 線在基線（估算的上緣是 0.88）下面一點點
        assert!(u[2].line_h >= 1.0 && u[2].line_y > set.size * 0.9 && u[2].line_y < set.size * 1.2);
        assert_eq!(set.rsegs.iter().map(|g| g.fade).collect::<Vec<_>>(), [1.0]);
        // 縮小、放大：寬跟著變，這一列一樣高；放大的字往上凸、讀音跟著往上
        let big = row("[overlay]\npart_style = \"dim_small\"\nemphasis_style = \"large\"\n");
        let v = units(&big);
        assert!(v[0].size < big.size && v[1].size == big.size && v[2].size > big.size);
        assert!(v[0].w < u[0].w && v[1].w == u[1].w && v[2].w > u[2].w);
        assert_eq!((big.body_h, big.ruby_h), (plain.body_h, plain.ruby_h));
        let dy = |x: &WUnit| x.runs.row_data(0).expect("有字").dy;
        assert!(dy(&v[0]) > dy(&v[1]) && dy(&v[1]) > dy(&v[2]));
        let ruby = |r: &WRow| r.rsegs.row_data(0).expect("有讀音").dy;
        assert!(ruby(&big) < ruby(&set));
    }

    /// 相鄰的強調單位：線接成一條，中間不畫外框的邊。
    #[test]
    fn the_lines_of_neighbouring_units_join() {
        let mut doc = read_as(FormatId::A2, LRC.as_bytes(), &ReadOptions::default())
            .expect("A2 讀得了")
            .expect("讀檔")
            .document;
        for w in &mut doc.tracks[0].lines[0].words[..2] {
            w.emphasis = true;
        }
        let scene = Display::build(&doc, &Options::default()).scene_at(5_500);
        let rows = rows_of(&scene, &karastella_view::look::look(None), &no_fonts());
        let u: Vec<WUnit> = rows[0].units.iter().collect();
        assert!(u[0].line_l > 0.0 && u[0].line_r == 0.0);
        assert!(u[1].line_l == 0.0 && u[1].line_r > 0.0);
    }

    #[test]
    fn countdown_goes_on_the_row_about_to_be_sung() {
        let d = display(LRC, Some(3_000));
        // 前奏中（第一句前空 5 秒）：有倒數
        let s = d.scene_at(3_000);
        assert!(s.countdown.is_some());
        assert!(countdown_row(&s).is_some());
        // 唱的時候沒有倒數
        assert!(countdown_row(&d.scene_at(5_500)).is_none());
    }

    #[test]
    fn timing_runs_only_while_playing() {
        let t = Timing {
            clock_ms: 1000.0,
            anchor: 50.0,
            playing: true,
            rate: 1.0,
        };
        assert_eq!(t.at(150.0), 1100.0);
        let t = Timing { rate: 0.5, ..t };
        assert_eq!(t.at(150.0), 1050.0);
        let t = Timing {
            playing: false,
            ..t
        };
        assert_eq!(t.at(10_000.0), 1000.0);
    }

    #[test]
    fn the_timeline_gives_the_next_change() {
        let d = display(LRC, None);
        let tl = LyricsTimeline(d);
        let (_, lo, hi) = tl.scene_at(5_500);
        assert!(lo <= 5_500);
        assert!(hi.is_some_and(|h| h > 5_500));
    }
}
