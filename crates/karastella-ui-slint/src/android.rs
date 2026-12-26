//! Android 專用的接線：入口 `android_main`、系統記錄、系統語言，
//! 以及示範（`demo.rs`）裡只在 Android 跑的三段——觸控、App 裡的選檔畫面、輸出流先空轉再播。
//!
//! 從 `lib.rs`、`demo.rs` 原樣搬過來（只搬、不改行為），讓 Android 的程式落在自己的檔裡；
//! `lib.rs`、`demo.rs` 是桌面版。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use karastella_audio::player::{Command, Player};
use karastella_view::follow::State;

use slint::ComponentHandle;

use crate::{LyricsView, SharedPresenter, demo, intent};

/// Android 的系統記錄（liblog 的 `__android_log_write`；系統函式庫，沒有新套件）。
#[allow(unsafe_code)]
mod alog {
    use std::ffi::{CString, c_char, c_int};

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    /// 寫一行（優先度 INFO＝4）。字串裡的 NUL 拿掉。
    pub fn write(s: &str) {
        let Ok(text) = CString::new(s.replace('\0', "")) else {
            return;
        };
        // SAFETY: 兩個指標都指向以 NUL 結尾、在呼叫期間有效的字串；liblog 不保留指標。
        unsafe {
            __android_log_write(4, c"Karastella".as_ptr(), text.as_ptr());
        }
    }
}

/// 這個行程用掉幾個 pthread key（crate::local：Android 最多 128 個，用完就當場結束）。
#[allow(unsafe_code)]
mod keys {
    use std::ffi::{c_int, c_void};
    use std::sync::atomic::{AtomicUsize, Ordering};

    unsafe extern "C" {
        fn pthread_key_create(
            key: *mut c_int,
            drop: Option<unsafe extern "C" fn(*mut c_void)>,
        ) -> c_int;
        fn pthread_key_delete(key: c_int) -> c_int;
    }

    /// 系統每次給編號最小的空位：要幾個、馬上還，看最大的編號就知道用到第幾個了。只要一個的話，
    /// 中間剛好有人還過就會看少，所以多要幾個。要不到時回 None（已經快滿了）。
    fn used() -> Option<usize> {
        const TRY: usize = 8;
        let mut got: Vec<c_int> = Vec::with_capacity(TRY);
        for _ in 0..TRY {
            let mut k: c_int = 0;
            // SAFETY: `k` 在呼叫期間有效；沒有登記收尾的函式。
            if unsafe { pthread_key_create(&raw mut k, None) } != 0 {
                break;
            }
            got.push(k);
        }
        for k in &got {
            // SAFETY: 剛才要到的，沒有人用過，只還一次。
            unsafe {
                pthread_key_delete(*k);
            }
        }
        // 最高的一個位元是「有效」的記號
        let last = got.iter().map(|k| k & 0x7fff_ffff).max()?;
        (got.len() == TRY).then(|| (usize::try_from(last).unwrap_or(0) + 1).saturating_sub(TRY))
    }

    /// 比上次記的多了就記一行。
    pub fn note() {
        /// 剩不到三十個：要查是哪裡多用的
        const MANY: usize = 98;
        static LAST: AtomicUsize = AtomicUsize::new(0);
        let n = used();
        let shown = n.unwrap_or(usize::MAX);
        if LAST.fetch_max(shown, Ordering::Relaxed) >= shown {
            return;
        }
        match n {
            Some(n) if n < MANY => crate::say!("執行緒專用變數的位子：用了 {n} 個（最多 128）"),
            Some(n) => crate::say!("注意：執行緒專用變數的位子用了 {n} 個（最多 128），快滿了"),
            None => crate::say!("注意：執行緒專用變數的位子快要用完（最多 128）"),
        }
    }
}
pub(crate) use keys::note as note_keys;

/// [`crate::say!`] 在 Android 上寫進系統記錄（logcat，標籤 `Karastella`）。
pub(crate) fn log_write(s: &str) {
    alog::write(s);
}

/// Android 的系統語言（入口照 Activity 的設定填：語言＋地區，例：`zh-TW`）。
static ANDROID_LANG: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// 浮動歌詞開著沒有（播放器的開關照它顯示；切到背景照常播放與它無關；PV-301）。
static FLOATING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 浮動歌詞開著沒有。
pub(crate) fn floating() -> bool {
    FLOATING.load(std::sync::atomic::Ordering::SeqCst)
}

/// 記下浮動歌詞開著沒有（設定頁的開關、啟動時照設定打開）。
pub(crate) fn set_floating(on: bool) {
    FLOATING.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// 返回鍵（打點、設定頁以外；PV-414；每一層的去向照 android-flows §4.3）：
/// Studio 或對話框疊著＝關最上面那一層；新版設定頁＝取消；輸入一行字的卡片＝取消；選欄位＝完成；多選＝取消；
/// 選單開著＝關選單；選歌開著＝回上一層資料夾，已在最上層＝關選歌；
/// 其他（播放器或歌詞的最上層）：2 秒內連按兩次才退到背景（`moveTaskToBack`，App 不關、照樣播），第一次跳短訊息提醒。
/// 結束 App 只從選單（檔案 ▸ 結束）。一律回 true（接住，不讓系統關掉 Activity）。
pub(crate) fn on_back(ui: &LyricsView) -> bool {
    // Studio 與它的對話框疊在播放器上（design/tablet-adaptation §9 A-3）：先關最上面那一層
    if crate::window_stack::close_top() {
        return true;
    }
    use std::time::Instant;
    thread_local! {
        static LAST_BACK: Cell<Option<Instant>> = const { Cell::new(None) };
    }
    // 新版設定頁開著（焦點不在設定頁裡時才會到這裡）：照「取消」關掉
    let sh = ui.global::<crate::SettingsHost>();
    if sh.get_shown() {
        sh.invoke_cancel();
        return true;
    }
    let g = ui.global::<crate::Player>();
    // 授權說明卡＝先不要（android-flows §4.2）
    if g.get_perm_open() {
        g.invoke_perm_close();
        return true;
    }
    // 輸入一行字的卡片（清單改名、新清單）＝取消；選欄位＝完成；多選＝取消（android-flows §4.3；以前跳「再按一次退到背景」）
    if g.get_prompt_open() {
        g.invoke_prompt_done(false);
        return true;
    }
    if g.get_fields_open() {
        g.invoke_fields_done();
        return true;
    }
    if g.get_selecting() {
        g.invoke_select_action("cancel".into());
        return true;
    }
    if g.get_menu_shown() {
        g.set_close_menu_req(g.get_close_menu_req().wrapping_add(1));
        return true;
    }
    // 長按的選單卡：和點外面一樣關掉，不算「再按一次退到背景」的那一次
    if g.get_sheet_open() {
        g.invoke_sheet_dismiss();
        return true;
    }
    if g.get_browse_open() {
        if g.get_browse_can_up() {
            g.invoke_browse_up();
        } else {
            g.set_browse_open(false);
        }
        return true;
    }
    let now = Instant::now();
    let again = LAST_BACK
        .with(|c| c.get())
        .is_some_and(|t| now.duration_since(t) < BACK_TWICE);
    if again {
        LAST_BACK.with(|c| c.set(None));
        crate::say!("返回鍵：退到背景");
        intent::to_background();
    } else {
        LAST_BACK.with(|c| c.set(Some(now)));
        crate::say!("返回鍵：提醒再按一次");
        intent::toast_short(&crate::tc(
            "Player",
            "",
            "再按一次返回鍵，{app} 會轉到背景繼續播放",
        ));
    }
    true
}

/// 連按兩次返回的間隔（Android 慣例的 2 秒；PV-414）。
const BACK_TWICE: Duration = Duration::from_secs(2);

/// 在 App 裡時浮動歌詞怎麼辦（`[overlay] android_in_app`；PV-476）：
/// 0＝App 顯示自己的歌詞（播放畫面、打點）時藏起來（預設）、1＝在 App 裡就藏起來、2＝一直顯示。
static IN_APP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// 照設定檔重讀 [`IN_APP`]（啟動時、設定畫面關掉後）。
pub(crate) fn load_in_app(dir: &std::path::Path) {
    let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false) else {
        return;
    };
    let layer = karastella_core::settings::store::load(&cd).layer;
    let v = match crate::tablet_settings::lookup(&layer, &["overlay", "android_in_app"]) {
        Some(karastella_core::settings::Value::Str(s)) if s == "app" => 1,
        Some(karastella_core::settings::Value::Str(s)) if s == "never" => 2,
        _ => 0,
    };
    IN_APP.store(v, std::sync::atomic::Ordering::SeqCst);
}

/// 浮動歌詞該不該藏起來：`visible`＝App 看得到、`lyrics_screen`＝正顯示自己的歌詞（播放畫面或打點，沒有設定畫面、
/// Studio 或對話框蓋著）。
pub(crate) fn overlay_should_hide(visible: bool, lyrics_screen: bool) -> bool {
    match IN_APP.load(std::sync::atomic::Ordering::SeqCst) {
        1 => visible,
        2 => false,
        _ => visible && lyrics_screen,
    }
}

/// 設定檔的 `[overlay] android_floating`（浮動歌詞要不要開著）。
pub(crate) fn floating_setting(dir: &std::path::Path) -> bool {
    let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false) else {
        return false;
    };
    let layer = karastella_core::settings::store::load(&cd).layer;
    matches!(
        crate::tablet_settings::lookup(&layer, crate::tablet_settings::FLOATING),
        Some(karastella_core::settings::Value::Bool(true))
    )
}

/// 設定檔的 `[overlay] android_lyrics_tree`（選過的歌詞資料夾；沒有時 None）。
pub(crate) fn lyrics_trees(dir: &std::path::Path) -> Vec<String> {
    karastella_core::sandbox::ConfigDir::open(dir, false)
        .map(|cd| {
            crate::tablet_settings::lyrics_trees(&karastella_core::settings::store::load(&cd).layer)
        })
        .unwrap_or_default()
}

/// App 資料夾 `fonts/` 放進來的字型家族（[`register_user_fonts`] 登記的；設定頁挑字型用）。
static USER_FAMILIES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// 明體包裝好的位置（App 資料夾底下）。
const FONTPACK_DIR: &str = "fontpack/mincho";

/// 系統裡有諺文的字型家族（前面的先用：Samsung 的有好幾種粗細；其他裝置是 Noto）。
const HANGUL_FAMILIES: [&str; 5] = [
    "SamsungKorean_v2.0",
    "SamsungKorean_v3.0",
    "SamsungKorean",
    "Noto Sans CJK KR",
    "Noto Sans KR",
];

/// 諺文找不到字時用系統的韓文字型。字型套件照系統的 `fonts.xml` 登記後備，韓文那一筆只寫語言（`ko`）、沒寫文字系統，
/// 所以它沒登記到諺文：韓文介面與清單裡的韓文歌名都畫成方框。
fn hangul_fallback() {
    use slint::fontique_012::fontique::Script;
    let mut c = slint::fontique_012::shared_collection();
    let ids: Vec<_> = HANGUL_FAMILIES
        .iter()
        .filter_map(|n| c.family_id(n))
        .collect();
    if ids.is_empty() {
        crate::say!("字型：系統裡找不到韓文字型，諺文可能畫不出來");
        return;
    }
    c.set_fallbacks(Script::from_bytes(*b"Hang"), ids.into_iter());
}

/// App 資料夾的 `fonts/`、額外資料夾與明體包：同名用哪一份、停用、改用照設定的 `[fonts]`（和 PC 同一套，
/// [`crate::fontlibrary`]；字型集合整個行程共用）。主 App 與浮動歌詞的行程各叫一次；明體包裝好之後再叫一次。
/// 回登記了的字型家族。
pub(crate) fn register_user_fonts(dir: &std::path::Path) -> Vec<String> {
    // 上次讀過的字型不重讀（folder-scan §5）
    crate::remember_folders(dir);
    let layer = karastella_core::sandbox::ConfigDir::open(dir, false)
        .ok()
        .map(|d| karastella_core::settings::store::load(&d).layer);
    let pack = dir.join(FONTPACK_DIR);
    let families =
        crate::fontlibrary::start(Some(dir), pack.is_dir().then_some(pack), layer.as_ref());
    hangul_fallback();
    let mine = crate::fontlibrary::user_families();
    if !mine.is_empty() {
        crate::say!("fonts/ 的字型：{} 個字型家族", mine.len());
    }
    if let Ok(mut u) = USER_FAMILIES.lock() {
        *u = mine;
    }
    families
}

/// 內建樣式包的 `skin.toml`（和 PC 版同一份：`apps/karastella_qt/skins/`）。APK 裡沒有那個資料夾，編進程式裡。
const BUILTIN_SKIN_FILES: [(&str, &[u8]); 2] = [
    (
        "ktv-classic",
        include_bytes!("../../../apps/karastella_qt/skins/ktv-classic/skin.toml"),
    ),
    (
        "minimal-window",
        include_bytes!("../../../apps/karastella_qt/skins/minimal-window/skin.toml"),
    ),
];

/// 系統的三個顏色（視窗底色、文字、強調色）：浮動歌詞的行程由 Java 交來（啟動時與深色模式換了時），
/// 主 App 每次問 Activity。
static SYSTEM_COLORS: std::sync::Mutex<Option<[String; 3]>> = std::sync::Mutex::new(None);

/// 記下系統色（"#rrggbb,#rrggbb,#rrggbb"；格式不對的不收）。
pub(crate) fn set_system_colors(s: &str) {
    let v: Vec<&str> = s.split(',').map(str::trim).collect();
    let ok = |c: &str| {
        c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
    };
    if let [a, b, c] = v.as_slice()
        && ok(a)
        && ok(b)
        && ok(c)
        && let Ok(mut g) = SYSTEM_COLORS.lock()
    {
        *g = Some([(*a).to_string(), (*b).to_string(), (*c).to_string()]);
    }
}

/// 樣式包的 `system:window`／`system:text`／`system:highlight` 換成 Android 的系統色（PC 版照 Windows；PV-310）。
pub(crate) fn system_color(name: &str) -> Option<String> {
    // 主 App：每次問 Activity（深色模式換了也跟上）；浮動歌詞的行程沒有 Activity，用 Java 交來的
    if let Some(s) = crate::intent::system_colors() {
        set_system_colors(&s);
    }
    let g = SYSTEM_COLORS.lock().ok()?;
    let c = g.as_ref()?;
    match name {
        "system:window" => Some(c[0].clone()),
        "system:text" => Some(c[1].clone()),
        "system:highlight" => Some(c[2].clone()),
        _ => None,
    }
}

/// 你的設定蓋在樣式包上面，系統色換成 Android 的（[`crate::skinned`] 的 Android 版）。
pub(crate) fn skinned(
    layer: Option<&karastella_core::settings::Layer>,
    skin_overlay: &karastella_core::settings::Value,
) -> karastella_core::settings::Layer {
    karastella_view::skin::layer_with_colors(layer, skin_overlay, &system_color)
}

/// 設定的樣式包（`[overlay] skin`，和 PC 同一個鍵）讀成要蓋在設定下面的那一層（[`skinned`] 用）。
/// `builtin:<名稱>`＝內建的（編進程式裡）；其他＝工作資料夾或 App 資料夾的 `skins/<名稱>/`（名稱不能有路徑分隔符、不能以 `.` 開頭）。
/// 沒寫、找不到、讀不了時 None（照內建預設；PV-161）。附的字型註冊進這個行程的字型集合。
pub(crate) fn skin_overlay(
    dir: &std::path::Path,
    layer: Option<&karastella_core::settings::Layer>,
) -> Option<karastella_core::settings::Value> {
    let id = crate::skin_id_of(layer)?;
    if let Some(name) = id.strip_prefix("builtin:") {
        let Some((_, bytes)) = BUILTIN_SKIN_FILES.iter().find(|(n, _)| *n == name) else {
            crate::say!("樣式包：沒有內建的 {name}，照內建預設");
            return None;
        };
        let files = std::collections::BTreeMap::from([("skin.toml".to_string(), bytes.to_vec())]);
        let installed: Vec<String> = crate::installed_families().into_iter().collect();
        return match karastella_core::skin::parse(&files, &installed) {
            Ok(skin) => {
                crate::say!("樣式包：{}（內建）", skin.name);
                Some(karastella_view::skin::from_json(&skin.overlay))
            }
            Err(r) => {
                crate::say!("樣式包讀不了（{}）：{}；照內建預設", r.reason, r.detail);
                None
            }
        };
    }
    if id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    // 設定頁匯入的在工作資料夾；沒有設定、或那裡沒有時看 App 資料夾
    let d = crate::skin_dir(&id, layer).unwrap_or_else(|| dir.join("skins").join(&id));
    if !d.is_dir() {
        crate::say!("樣式包：找不到 skins/{id}，照內建預設");
        return None;
    }
    match crate::load_skin(&d) {
        Ok(v) => Some(v),
        Err(e) => {
            crate::say!("{e}；照內建預設");
            None
        }
    }
}

/// 平板設定頁挑字型的候選：`fonts/` 放進來的字型家族＋系統的 Noto CJK（＝思源的字形），照名稱排。
pub(crate) fn font_candidates() -> Vec<String> {
    let mut v: Vec<String> = USER_FAMILIES.lock().map(|u| u.clone()).unwrap_or_default();
    let mut sys: Vec<String> = crate::installed_families()
        .into_iter()
        .filter(|f| f.contains("CJK") && !v.contains(f))
        .collect();
    sys.sort();
    v.extend(sys);
    v.truncate(40);
    v
}

/// 浮動歌詞的行程（`:overlay`，沒有 Activity）由 Java 交來系統語言（`Locale.toLanguageTag`，例：`zh-TW`）。
pub(crate) fn set_system_lang(tag: &str) {
    if !tag.is_empty() {
        let _ = ANDROID_LANG.set(tag.to_string());
    }
}

/// 系統語言（[`crate::select_language`] 用）；入口還沒填時是 None。
pub(crate) fn system_lang() -> Option<String> {
    ANDROID_LANG.get().cloned()
}

/// 照和電腦版共用的外觀設定（`[general] appearance`：跟隨系統、淺色、深色；沒有編輯器的打包沒有 look.rs，一律跟隨系統）。
#[cfg(kt_studio_ui)]
pub(crate) fn use_appearance(dir: &std::path::Path) {
    let set = karastella_core::sandbox::ConfigDir::open(dir, false)
        .ok()
        .map(|d| karastella_core::settings::store::load(&d).layer)
        .and_then(|l| match l.get(&["general", "appearance"]) {
            Some(karastella_core::settings::Value::Str(s)) => crate::look::index_of(s),
            _ => None,
        });
    crate::look::set(set.unwrap_or(0));
}

/// Android 的入口：App 自己的外部資料夾（`/sdcard/Android/data/<套件>/files/`）裡有音檔就播它、
/// 歌詞照歌詞探索找（工作目錄＝那個資料夾）、有 `karastella.toml` 就照它；什麼都沒有時跑內建的合成示範。
/// 選檔的系統對話框（SAF）是下一步；這一步先用 adb 或檔案管理員把檔放進那個資料夾。
// Android 的入口一定要不改名地匯出（android-activity 照名字找）；只有這個函式放行
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    // 最後才收：這條執行緒專用的變數
    let _locals = crate::local::End;
    let dir = app.external_data_path();
    let cfg = app.config();
    if let Some(lang) = cfg.language() {
        let tag = match cfg.country() {
            Some(c) if !c.is_empty() => format!("{lang}-{c}"),
            _ => lang,
        };
        let _ = ANDROID_LANG.set(tag);
    }
    // 這次的 Activity（同一個行程裡關掉再打開時要換成新的；intent::remember）
    intent::remember(&app);
    let mine = intent::mine();
    // Slint 沒人接的返回鍵（Studio 或對話框疊著、焦點在側欄的按鈕上）交給 Rust（不然 Android 會關掉或切走 App）
    if !intent::register_back() {
        crate::say!(
            "返回鍵：這個打包的 Java 沒有 nativeBack（焦點不在播放器時返回鍵會關掉或切走 App）"
        );
    }
    // 「用 Karastella 開啟／分享」送來的檔：先存進 opened/（要在 init 之前，init 會拿走 app）
    #[cfg_attr(not(kt_studio_ui), allow(unused_mut))]
    let mut received = dir.as_deref().map(|d| intent::receive(&app, d));
    if let Some(r) = &received {
        if !r.action.is_empty() || !r.saved.is_empty() || !r.skipped.is_empty() {
            crate::say!(
                "送來的檔：動作 {:?}、存好 {:?}、略過 {:?}",
                r.action,
                r.saved,
                r.skipped
            );
        }
    }
    #[cfg(kt_studio_ui)]
    if let Some(r) = &mut received {
        crate::backup_ui::take_sent(&mut r.saved);
        if !r.saved.is_empty() {
            crate::backup_ui::no_start_card();
        }
    }
    // 授權與第三方聲明的清單在 APK 的 assets/licenses/（要看時才讀）
    {
        let app = app.clone();
        crate::notices::set_embedded(move || read_licenses(&app));
    }
    // 新版：明體包要讀 APK 裡的檔（init 會拿走 app，先留一份）
    #[cfg(feature = "app-next")]
    let app_assets = app.clone();
    if let Err(e) = slint::android::init(app) {
        crate::say!("Slint 的 Android 後端起不來：{e}");
        return;
    }
    // 示範（之後的打點畫面也一樣）不打字：Slint 的文字輸入 View 不拿焦點，實體鍵盤的按下才不會被輸入法接走（R0 的 S5）
    intent::text_input(false);
    // 有文字框拿到焦點時才讓它拿焦點、叫出螢幕鍵盤（Studio 與對話框經 window_stack 報；播放器在 wire_touch）
    crate::window_stack::set_typing_hook(intent::text_input);
    crate::window_stack::set_tv(intent::is_tv());
    #[cfg(kt_studio_ui)]
    if let Some(d) = &dir {
        use_appearance(d);
    }
    // 上次還原備份做到一半被關掉：先退回（在讀設定、字型、清單之前）
    #[cfg(kt_studio_ui)]
    if let Some(d) = &dir {
        crate::backup_ui::recover(d);
    }
    // App 資料夾 fonts/ 的字型
    if let Some(d) = &dir {
        register_user_fonts(d);
    }
    // 新版：明體包（第一次啟動複製，之後只核對；畫面建起來之前註冊好）
    #[cfg(feature = "app-next")]
    if let Some(d) = &dir {
        fontpack::ensure(&app_assets, d);
    }
    // Studio 的讀音自動推測：辭典在背景從 APK 複製到 App 資料夾（第一次才複製；之後只核對），好了才交給 Studio
    #[cfg(feature = "android-studio")]
    if let Some(d) = &dir {
        dictionary::ensure_background(app_assets.clone(), d.clone());
    }
    if let Some(d) = &dir {
        crate::remember_folders(d);
        // 開第一首歌以前就開始改名，開歌時不必等
        rename_shared_lyrics(d);
    }
    // 歌詞資料夾：選過的話啟動時在背景同步一次（只加不刪；結果寫進記錄）
    if let Some(d) = &dir {
        let trees = lyrics_trees(d);
        if !trees.is_empty() {
            let d = d.clone();
            std::thread::spawn(move || {
                for tree in trees {
                    match intent::sync_lyrics(&tree, &d) {
                        Ok(r) => crate::say!(
                            "歌詞資料夾 {}：啟動時同步，複製 {}、原本就有 {}、略過 {}",
                            crate::tablet_settings::tree_label(&tree),
                            r.copied,
                            r.same,
                            r.skipped
                        ),
                        Err(e) => crate::say!("歌詞資料夾：{e}"),
                    }
                }
            });
        }
    }
    // 在 App 裡時浮動歌詞怎麼辦（PV-476）：打開浮動歌詞之前先讀，一開始就照它藏著
    if let Some(d) = &dir {
        load_in_app(d);
        let _ = intent::overlay_hidden(overlay_should_hide(true, true));
    }
    // 浮動歌詞：設定是開著的就一起打開。權限被收回時不在開 App 的時候帶去系統設定：
    // 打開設定頁時開關改回關，再打開時出說明卡（android-flows §4.2）
    if let Some(d) = &dir
        && floating_setting(d)
        && intent::overlay_granted() != Some(false)
        && intent::overlay(true) == Some(true)
    {
        set_floating(true);
        crate::say!("浮動歌詞：照設定打開");
    }
    let mut args = match &dir {
        Some(d) => {
            if let Err(e) = std::env::set_current_dir(d) {
                crate::say!("工作目錄設不成 {}：{e}", d.display());
            }
            // 擴充外掛（App 資料夾的 `extensions/` 與設定的搜尋路徑）：開第一首歌之前
            let layer = karastella_core::sandbox::ConfigDir::open(d, false)
                .ok()
                .map(|cd| karastella_core::settings::store::load(&cd).layer);
            crate::ext::install_in(layer.as_ref(), Some(d), &[]);
            let saved = received
                .as_ref()
                .map(|r| r.saved.as_slice())
                .unwrap_or_default();
            android_args(d, saved)
        }
        None => demo::Args::default(),
    };
    // 新版：記住的播放清單還原（player.md §1.3）；不是從分享或「用 Karastella 開啟」進來時，接著播上次那一首
    #[cfg(feature = "app-next")]
    if let Some(d) = &dir
        && received.as_ref().is_none_or(|r| r.saved.is_empty())
        && let Some(p) = crate::player_ui::restore(d)
        && p.exists()
    {
        crate::say!("播放器：還原清單，接著播 {}", p.display());
        args = android_args(d, &[p]);
    }
    // 一輪一輪跑：選檔畫面選了別的檔（或 App 開著時分享進來）就用新檔重新開一輪
    loop {
        note_keys();
        crate::say!(
            "R2 示範：系統語言 {:?}、資料夾 {:?}、音檔 {:?}、歌詞 {:?}、設定 {:?}",
            ANDROID_LANG.get(),
            dir,
            args.audio,
            args.lyrics,
            args.config
        );
        // 你加入的資料夾裡的歌：佔位檔先從授權整個複製過來（android-flows §4.1；player_folders）
        // 複製不成（來源刪了、授權收回、空間不夠）就不開這一輪（0 位元組的佔位檔開不了，會讓 App 結束）：
        // 說原因、退回 App 資料夾
        #[cfg(feature = "app-next")]
        if let (Some(d), Some(a)) = (dir.clone(), args.audio.clone()) {
            let a = std::path::Path::new(&a);
            if crate::player_folders::needs_copy(&d, a) {
                intent::toast_short(&crate::tc(
                    "Player",
                    "",
                    "正在從您加入的資料夾讀取這首歌曲…",
                ));
            }
            if let Err(e) = crate::player_folders::materialize(&d, a) {
                let msg = e.text();
                crate::say!("加入的資料夾：{msg}");
                intent::toast(&msg);
                args = android_args(&d, &[]);
            }
        }
        set_audio(args.audio.clone());
        // 選來的、或你加入的資料夾裡的歌：開不了時說原因、回到 App 資料夾，不結束 App
        let only_lyrics = args
            .lyrics
            .clone()
            .filter(|_| args.audio.is_none())
            .map(std::path::PathBuf::from);
        let picked = only_lyrics.is_some()
            || args.audio.as_deref().is_some_and(|a| {
                dir.as_deref().is_some_and(|d| {
                    !std::path::Path::new(a).starts_with(d)
                        || a.contains("/opened/")
                        || std::path::Path::new(a).starts_with(d.join("folders"))
                })
            });
        // 什麼都沒指定（範例）：再開不了就沒有退路了
        let bare = args.audio.is_none() && args.lyrics.is_none();
        match demo::run(args) {
            Ok(demo::Next::Open(saved)) => match &dir {
                Some(d) => {
                    OPENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    args = android_args(d, &saved);
                }
                None => break,
            },
            Ok(demo::Next::Done) => break,
            // 選來的歌開不了（最常見：找不到歌詞）：跳訊息說原因、回到 App 資料夾的那一首繼續（不默默換掉）。
            // App 資料夾的那一首也開不了（檔壞了）時開範例：App 直接結束的話，每次打開都會馬上關掉
            Err(e) if !bare && dir.is_some() => {
                let e = e.to_string();
                crate::say!("這首開不了：{e}");
                let waiting = only_lyrics.filter(|_| crate::ext::missed());
                let msg = if waiting.is_some() {
                    crate::tc(
                        "Player",
                        "",
                        "擴充外掛仍在準備中，完成後將自動重新載入歌詞。",
                    )
                } else if e.contains("找不到此歌曲的歌詞") {
                    crate::tc(
                        "TapTablet",
                        "",
                        "找不到此曲的歌詞。請一併選取同名的 .lrc，或在設定中開啟「直接讀音樂與歌詞」",
                    )
                } else {
                    crate::tf("TapTablet", "無法開啟這首歌曲：{0}", &[&e])
                };
                intent::toast(&msg);
                args = android_args(dir.as_deref().unwrap_or(std::path::Path::new(".")), &[]);
                if !picked {
                    args.audio = None;
                }
                if waiting.is_some() {
                    reload_when_ready(waiting, None);
                }
            }
            Err(e) => {
                crate::say!("示範結束：{e}");
                break;
            }
        }
    }
    // 主程式到這裡就結束了：Activity 還在的話，留著的畫面怎麼點都沒反應，關掉它（下次打開由自動存檔復原）
    crate::say!("主程式結束");
    intent::loop_ended(mine);
}

/// Android 示範的參數：資料夾裡的音檔與設定；送來的（選好的）檔優先——有音檔就播它（歌詞照同名檔找，
/// 一起選的歌詞在同一個 `opened/`）；只有歌詞就照歌詞嗶。
fn android_args(d: &std::path::Path, saved: &[std::path::PathBuf]) -> demo::Args {
    ensure_config(d);
    let mut args = demo::args_from_dir(d);
    if saved.is_empty() {
        return args;
    }
    let names: Vec<String> = saved
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    match demo::pick_from_names(&names).0 {
        Some(a) => {
            // 選到的檔：複製進 opened/ 的，或「所有檔案存取權」開著時的真實路徑（PV-317）
            let audio = saved
                .iter()
                .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == a))
                .cloned()
                .unwrap_or_else(|| d.join("opened").join(&a));
            args.audio = Some(audio.to_string_lossy().into_owned());
            // 歌詞照和浮動歌詞、PC 同一套探索找（PV-312）：改選歌詞記的 → 工作目錄 → 同名檔
            // （opened/ 裡一起選的）→ 歌詞資料夾（預設 lyrics/＝karastella_lyrics 同步來的，模糊比對）→ 內嵌標籤
            args.lyrics = discover_lyrics(d, &audio);
        }
        None => {
            args.audio = None;
            args.lyrics = saved.first().map(|p| p.to_string_lossy().into_owned());
        }
    }
    args
}

/// 主 App 開的這首照探索找歌詞檔（和浮動歌詞同一套選項：`android_overlay::discovery_for`）。找到的是內嵌標籤
/// （沒有歌詞檔）或都沒有時 None——交給示範照舊找（同名檔、內嵌標籤），找不到再說「找不到歌詞」。
fn discover_lyrics(d: &std::path::Path, audio: &std::path::Path) -> Option<String> {
    discover_song(
        d,
        karastella_core::discovery::Song {
            path: Some(audio.to_string_lossy().into_owned()),
            ..karastella_core::discovery::Song::default()
        },
    )
}

/// 同 [`discover_lyrics`]，知道的是曲名與演出者（音檔有就一起給）：別的 App 正在播的那首（`other_song`）。
pub(crate) fn discover_song(
    d: &std::path::Path,
    song: karastella_core::discovery::Song,
) -> Option<String> {
    let cd = karastella_core::sandbox::ConfigDir::open(d, false).ok();
    let layer = cd
        .as_ref()
        .map(|c| karastella_core::settings::store::load(c).layer);
    let dopts = crate::android_overlay::discovery_for(d, layer.as_ref());
    let chosen = crate::songlyrics::chosen_of(cd.as_ref(), &song);
    // 換歌的路上：先用現成的索引，找不到才重建一次（剛加進來的歌詞）
    let mut index = crate::lyric_index::latest(&dopts);
    let mut cands = crate::song::candidates(&song, &dopts, &index, chosen.as_ref());
    if cands.is_empty() {
        index = crate::lyric_index::fresh(&dopts);
        cands = crate::song::candidates(&song, &dopts, &index, chosen.as_ref());
    }
    crate::say!(
        "歌詞探索：歌詞資料夾 {:?}、候選 {} 份",
        dopts
            .folders
            .iter()
            .map(|f| f.path.display().to_string())
            .collect::<Vec<_>>(),
        cands.len()
    );
    let f = crate::song::find_song_with(&song, &dopts, &index, chosen.as_ref())?;
    crate::say!("歌詞：{}", f.from);
    f.candidate.path.map(|p| p.to_string_lossy().into_owned())
}

/// App 資料夾還沒有設定檔時建一個空的（暫定 PV-302）：示範程式只在一開始有設定檔時才每秒看它、改了即時套用，
/// 平板的設定頁與延遲校正都寫這個檔。經核心的設定模組（`store::save` 沒有變更＝照目前內容寫回，沒有檔就是空檔）。
fn ensure_config(d: &std::path::Path) {
    if d.join(karastella_core::settings::FILE_NAME).exists() {
        return;
    }
    let r = karastella_core::sandbox::ConfigDir::open(d, false)
        .map_err(|e| format!("{e:?}"))
        .and_then(|cd| {
            karastella_core::settings::store::save(&cd, &[]).map_err(|e| format!("{e:?}"))
        });
    match r {
        Ok(()) => crate::say!("建了空的設定檔（App 資料夾）"),
        Err(e) => crate::say!("設定檔建不了：{e}"),
    }
}

thread_local! {
    /// 播放器的畫面（[`back_unhandled`] 用；事件迴圈的執行緒上才碰）
    static PLAYER: RefCell<Option<slint::Weak<LyricsView>>> = const { RefCell::new(None) };
}

/// 目前這一輪的播放器畫面（事件迴圈的執行緒上叫）。
#[cfg(feature = "app-next")]
pub(crate) fn player_view() -> Option<LyricsView> {
    PLAYER.with(|p| p.borrow().as_ref().and_then(slint::Weak::upgrade))
}

/// 播放器的畫面接好了沒（Java 的 UI 執行緒問，所以放在執行緒之間共用的地方）。
static PLAYER_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 播放器的畫面接好了沒（[`intent`] 的 `nativeBack` 用）。
pub(crate) fn player_ready() -> bool {
    PLAYER_READY.load(std::sync::atomic::Ordering::Acquire)
}

/// 沒人接的返回鍵（焦點在播放器的按鍵區以外，例：按過側欄的「＋」之後焦點在那顆按鈕上）：照焦點在播放器時
/// 同一條路處理（打點畫面回顯示、設定頁取消、其他照 [`on_back`] 一層一層關、最上層連按兩次退到背景）。
/// 以前這種情況 Android 照預設把 App 切到背景。
pub(crate) fn back_unhandled() {
    let ui = PLAYER.with(|p| p.borrow().as_ref().and_then(slint::Weak::upgrade));
    let handled = ui.is_some_and(|u| u.invoke_key(slint::platform::Key::Back.into(), false, false));
    if !handled {
        // 播放器沒接（不該發生）：照 Android 的慣例退到背景，App 不關
        intent::to_background();
    }
}

#[cfg(kt_studio_ui)]
thread_local! {
    /// 每秒看一次深淺色（[`crate::look::keep`]）
    static LOOK: slint::Timer = slint::Timer::default();
}

/// 深淺色照設定；系統切換時 Slint 一律換成系統的，選了固定的要換回來。
#[cfg(kt_studio_ui)]
fn keep_look(ui: &LyricsView) {
    crate::look::keep(ui.window());
    LOOK.with(|t| {
        let w = ui.as_weak();
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || {
                if let Some(ui) = w.upgrade() {
                    crate::look::keep(ui.window());
                }
            },
        );
    });
}

/// 平板的觸控（PV-145）：點一下＝空白鍵、左右滑＝← →（和鍵盤同一套）。
pub(crate) fn wire_touch(ui: &LyricsView) {
    ui.set_touch(true);
    PLAYER.with(|p| *p.borrow_mut() = Some(ui.as_weak()));
    #[cfg(kt_studio_ui)]
    keep_look(ui);
    PLAYER_READY.store(true, std::sync::atomic::Ordering::Release);
    // 播放器的文字框（選歌的搜尋、輸入卡、設定頁）拿到焦點時才開文字輸入 View（叫得出螢幕鍵盤）
    // 上面疊著編輯器或對話框時由它們自己報（底下這一層也收得到同一個通知）
    ui.on_typing_changed(|on| {
        if !crate::window_stack::stacked() {
            intent::text_input(on);
        }
    });
    // 返回鍵從選歌的搜尋框、清單的輸入框冒泡上來（player.slint 的 back-key）：和其他地方的返回鍵同一套處理
    let w = ui.as_weak();
    ui.global::<crate::Player>().on_back_key(move || {
        if let Some(u) = w.upgrade() {
            on_back(&u);
        }
    });
    // 點一下＝空白鍵只留給打點（點一下打點）與沒有播放器按鈕的示範畫面；播放畫面點歌詞區不再暫停／繼續，
    // 只用播放鍵控制（上滑回桌面的手勢也會點到歌詞區、造成暫停；PV-145 改）
    let w = ui.as_weak();
    ui.on_tap(move || {
        if let Some(u) = w.upgrade() {
            crate::player_focus::mark_touch();
            if u.get_tap_mode() || !u.global::<crate::Player>().get_on() {
                u.invoke_key(" ".into(), false, false);
            }
        }
    });
    let w = ui.as_weak();
    ui.on_swipe(move |forward| {
        if let Some(u) = w.upgrade() {
            let k = if forward { "." } else { "," };
            crate::player_focus::mark_touch();
            u.invoke_key(k.into(), false, false);
        }
    });
}

/// 換歌：長按叫出系統的選檔畫面；每 0.3 秒看一次有沒有選好的（或 App 開著時分享進來的）檔，
/// 有就放進 `next`、結束這一輪，交給入口用新檔重新開（暫定，PV-146）。回傳的計時器要留著。
/// 音樂資料夾的選歌清單點了一首（設定頁那邊放進來；`wire_picker` 的計時器拿走、換歌）。
pub(crate) static PENDING_OPEN: std::sync::Mutex<Option<Vec<std::path::PathBuf>>> =
    std::sync::Mutex::new(None);

/// App 現在看得到嗎（播放器每 0.25 秒看一次；`tap_screen` 的計時器寫）。
pub(crate) static VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// 疊在播放器上的 Studio 開著嗎（沒有編進 Studio 的打包一律沒有）。
pub(crate) fn studio_open() -> bool {
    #[cfg(kt_studio)]
    {
        crate::studio_app::is_open_on_android()
    }
    #[cfg(not(kt_studio))]
    {
        false
    }
}

/// 有不能被重建畫面打斷的東西開著嗎。
fn holds_screen() -> bool {
    #[cfg(kt_studio_ui)]
    if crate::backup_ui::holds_screen() {
        return true;
    }
    studio_open()
}

pub(crate) fn wire_picker(
    ui: &LyricsView,
    next: Rc<RefCell<Option<Vec<std::path::PathBuf>>>>,
) -> slint::Timer {
    ui.on_long_press(|| {
        if intent::pick() {
            crate::say!("叫出選檔畫面");
        } else {
            crate::say!("選檔畫面沒叫出來（已經開著，或這個 APK 沒有 Java 那一段）");
        }
    });
    // 選歌清單點的那一首（直接用真實路徑）：有就交給 `next`、結束這一輪
    let take: Rc<dyn Fn() -> bool> = {
        let next = next.clone();
        Rc::new(move || {
            // Studio、備份與還原的對話框開著時不換歌：換歌會重建整個畫面，它們就看不到了（沒儲存的內容困在裡面、
            // 還原之後的重新讀取沒有做）；關掉之後再換
            if holds_screen() {
                return false;
            }
            let Some(paths) = PENDING_OPEN.lock().ok().and_then(|mut g| g.take()) else {
                return false;
            };
            crate::say!("選歌清單：開 {:?}", paths);
            *next.borrow_mut() = Some(paths);
            let _ = slint::quit_event_loop();
            true
        })
    };
    #[cfg(kt_studio_ui)]
    let weak = ui.as_weak();
    #[cfg(kt_studio_ui)]
    if let Ok(dir) = std::env::current_dir() {
        crate::backup_ui::on_ready(ui, &dir);
    }
    let kick = take.clone();
    KICK.with(|k| {
        *k.borrow_mut() = Some(Rc::new(move || {
            kick();
        }))
    });
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(300),
        move || {
            if take() {
                return;
            }
            let Ok(dir) = std::env::current_dir() else {
                return;
            };
            if let Some(r) = intent::take(&dir) {
                #[cfg(kt_studio_ui)]
                let mut r = r;
                crate::say!("選好的檔：存好 {:?}、略過 {:?}", r.saved, r.skipped);
                // Studio 或對話框在等的（開檔、批次、加入字型…）：交給它，不拿去播
                if intent::deliver(&r.saved) {
                    return;
                }
                #[cfg(kt_studio_ui)]
                if crate::backup_ui::take_sent(&mut r.saved) {
                    if let Some(ui) = weak.upgrade() {
                        crate::backup_ui::on_ready(&ui, &dir);
                    }
                    return;
                }
                if !r.saved.is_empty() {
                    // Studio、備份與還原的對話框開著時先記著，關掉之後再播
                    if holds_screen() {
                        if let Ok(mut g) = PENDING_OPEN.lock() {
                            *g = Some(r.saved);
                        }
                        return;
                    }
                    *next.borrow_mut() = Some(r.saved);
                    let _ = slint::quit_event_loop();
                }
            }
        },
    );
    timer
}

thread_local! {
    /// 換介面語言要重建畫面時記下的：哪一首、播到哪裡（影格）、在不在播；下一輪開播時接著（[`rebuild`]）。
    static CONTINUE_AT: RefCell<Option<(Option<String>, f64, bool)>> = const { RefCell::new(None) };
}

/// 介面語言改了（和現在畫面上的不同）嗎：照設定檔。
pub(crate) fn language_changed(dir: &std::path::Path) -> bool {
    karastella_core::sandbox::ConfigDir::open(dir, false).is_ok_and(|cd| {
        let layer = karastella_core::settings::store::load(&cd).layer;
        crate::language_of(Some(&layer)) != crate::codes::language()
    })
}

/// 「所有檔案存取權」真的開著時，共用空間的歌詞資料夾需要的話在背景改成新的名稱（shared_lyrics）。
/// App 啟動、回到前景（從系統設定授權回來）、關掉設定畫面時叫；沒有要改的就馬上回來。
pub(crate) fn rename_shared_lyrics(dir: &std::path::Path) {
    use crate::shared_lyrics::{NEW, OLD, SHARED};
    /// 改不成時說一次就好（每次回到前景都會再試）
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SHARED.busy() || !intent::all_files_on(dir) || intent::all_files_access(false) != Some(true)
    {
        return;
    }
    // 搬到一半的記號（App 資料夾裡）：下次啟動接著搬；沒有記號而兩個資料夾都有時是使用者自己放的，不動
    let (home, at) = (dir.to_path_buf(), dir.join("state/lyrics-move"));
    let mark = move |on: bool| {
        if let Ok(sb) = karastella_core::sandbox::Sandbox::open(&home, &Default::default()) {
            let _ = sb.create_dir_all(&home.join("state"));
            let _ = sb.write_atomic(
                &home.join("state/lyrics-move"),
                if on { b"1" } else { b"0" },
            );
        }
    };
    let resume = karastella_core::sandbox::read_any(&at, 16).is_ok_and(|b| b == b"1");
    if !resume {
        if !crate::shared_lyrics::pending(OLD.as_ref(), NEW.as_ref(), false) {
            return;
        }
        mark(true);
    }
    let started = SHARED.start(OLD.as_ref(), NEW.as_ref(), resume, move |r| match r {
        Ok(()) => {
            crate::say!("共用歌詞資料夾改名：{OLD} → {NEW}");
            mark(false);
        }
        Err(why) => {
            crate::say!("共用歌詞資料夾改不了名（{why:?}），照舊讀 {OLD}");
            // 只剩新的那邊已經有的同名檔：能搬的都搬了，兩個資料夾照樣都讀，不必每次回到前景再走一遍
            if why == crate::shared_lyrics::Why::Taken {
                mark(false);
            }
            if !TOLD.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let _ = slint::invoke_from_event_loop(move || {
                    intent::toast(&why.text(&|s: &str| crate::tc("Player", "", s)));
                });
            }
        }
    });
    if started {
        crate::say!("共用歌詞資料夾：開始改名");
    }
}

/// 換過幾次歌（一輪結束、用別的檔重新開）。
static OPENS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 開歌時外掛還沒編好、歌詞因此認不得，或共用的歌詞資料夾正在改名、還不能找（[`rename_shared_lyrics`]）：
/// 好了之後把這一首重新載入一次（編輯器、打點畫面開著時等它關掉；
/// 這段時間換了別的歌就不必了）。`lyrics`：只開了歌詞檔、沒有音檔時是那個檔，編好之後再開它。
/// `worth`：編好之後先問要不要重新載入（內建格式也開得了的檔，認成別的格式才要）。
pub(crate) fn reload_when_ready(
    lyrics: Option<std::path::PathBuf>,
    worth: Option<Box<dyn Fn() -> bool>>,
) {
    thread_local! {
        static POLL: slint::Timer = slint::Timer::default();
        /// 正在等的是哪一輪的、只開了歌詞檔的那一個
        static LYRICS_AT: Cell<Option<u32>> = const { Cell::new(None) };
        /// 哪一輪已經決定一定要重新載入（不必再問 `worth`）
        static SURE_AT: Cell<Option<u32>> = const { Cell::new(None) };
    }
    let opens = || OPENS.load(std::sync::atomic::Ordering::Relaxed);
    let at = opens();
    // 先開了一個歌詞檔、讀不了而退回 App 資料夾的那一首：編好之後要開的是那個歌詞檔，不是退回去的這一首
    if lyrics.is_none() && LYRICS_AT.with(Cell::get) == Some(at) {
        return;
    }
    // 同一輪先說了一定要（歌詞資料夾還沒搬完，現在這份可能不是該用的那一份）：後來的「看情況」不能蓋掉它
    if worth.is_some() && SURE_AT.with(Cell::get) == Some(at) {
        return;
    }
    SURE_AT.with(|s| s.set(worth.is_none().then_some(at)));
    LYRICS_AT.with(|l| l.set(lyrics.is_some().then_some(at)));
    POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || {
                if opens() != at
                    || (!crate::tap_screen::is_open() && crate::tap_screen::was_edited())
                {
                    POLL.with(slint::Timer::stop);
                    LYRICS_AT.with(|l| l.set(None));
                    return;
                }
                if studio_open()
                    || crate::tap_screen::is_open()
                    || !crate::ext::is_ready()
                    || crate::shared_lyrics::SHARED.busy()
                {
                    return;
                }
                POLL.with(slint::Timer::stop);
                LYRICS_AT.with(|l| l.set(None));
                if worth.as_ref().is_some_and(|w| !w()) {
                    return;
                }
                crate::say!("準備好了：重新載入歌詞");
                match &lyrics {
                    Some(p) => {
                        if let Ok(mut g) = PENDING_OPEN.lock() {
                            g.get_or_insert_with(|| vec![p.clone()]);
                        }
                        kick_open();
                    }
                    None => rebuild(),
                }
            },
        );
    });
}

/// 記下的那一首就是現在這一首嗎（Studio 開著時選了別的歌＝不是）。
fn is_this_song(song: &Option<String>) -> bool {
    *song == AUDIO.lock().ok().and_then(|a| a.clone())
}

/// 這一輪是重建、而且原本停著：開場照暫停（播放鈕的狀態要和播放器一致）。
pub(crate) fn continues_paused() -> bool {
    CONTINUE_AT.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|(song, _, playing)| !playing && is_this_song(song))
    })
}

/// 用現在這一首重建整個畫面（介面語言改了、剛關掉 Studio；每一輪開始時照設定選語言、重讀歌詞）。位置與播放、暫停都留著。
pub(crate) fn rebuild() {
    let at = KEPT.with(|k| {
        k.borrow()
            .as_ref()
            .and_then(|p| p.position())
            .map(|p| (p.frame, p.playing))
    });
    let song = AUDIO.lock().ok().and_then(|a| a.clone());
    if let Some((frame, playing)) = at {
        CONTINUE_AT.with(|c| *c.borrow_mut() = Some((song.clone(), frame, playing)));
    }
    crate::say!("重建畫面（同一首、同一個位置）");
    // Studio 開著時選了別的歌（先記著的）：換那一首，不蓋掉
    if let Ok(mut g) = PENDING_OPEN.lock() {
        g.get_or_insert_with(|| song.into_iter().map(std::path::PathBuf::from).collect());
    }
    kick_open();
}

thread_local! {
    /// 待開清單放了東西時馬上換歌（[`wire_picker`] 每一輪放進來；[`kick_open`] 叫它）。
    static KICK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// 待開清單剛放了一首（換歌、下一首、清單點歌）：馬上結束這一輪、用它開，不等每 0.3 秒看一次的計時器
/// （等計時器的話平均多等約 150 ms、最多 300 ms）。要在畫面的執行緒、
/// 放完待開清單（鎖已放開）之後呼叫。
pub(crate) fn kick_open() {
    if let Some(k) = KICK.with(|k| k.borrow().clone()) {
        k();
    }
}

/// 開輸出流之後先空轉多久才開始播。
const WARMUP_MS: u64 = 1_000;

thread_local! {
    /// 各輪之間留著的播放器：輸出流不關，換歌時用 [`Player::load`] 換音源（不必重開輸出流、不必再空轉）。
    /// 切歌慢：Android 平板上量到每換一首約 2 秒，其中 1 秒是新輸出流的空轉。
    static KEPT: RefCell<Option<Rc<Player>>> = const { RefCell::new(None) };
}

/// 上一輪留著的播放器的取樣率（沒有時 None）：音檔直接解成這個取樣率（邊解碼邊轉）。
/// 輸出流若剛好停了、[`player_for`] 改開新的，新的取樣率不同時播放器照常再轉一次（只是慢一點，結果一樣）。
pub(crate) fn kept_rate() -> Option<u32> {
    KEPT.with(|k| k.borrow().as_ref().map(|p| p.sample_rate()))
}

/// 這一輪的播放器：上一輪留著、輸出流還活著的就換歌沿用，沒有才開新的（並留著給下一輪）。回傳（播放器, 是不是沿用的）。
/// 沿用時速率、音量回到新的一輪的預設（1.0），上一首留下的事件丟掉。
pub(crate) fn player_for(
    pcm: karastella_audio::sound::Sound,
) -> Result<(Rc<Player>, bool), karastella_audio::player::AudioError> {
    if let Some(p) = KEPT.with(|k| k.borrow().clone()) {
        if p.events().take_stopped().is_none() {
            p.send(Command::Pause);
            p.load(pcm)?;
            p.send(Command::Rate(1.0));
            p.set_gain(1.0);
            let _ = p.events().take();
            return Ok((p, true));
        }
        crate::say!("播放器：上一輪的輸出流停了，開新的");
        KEPT.with(|k| *k.borrow_mut() = None);
    }
    let p = Rc::new(Player::open_default(pcm, Duration::from_secs(10))?);
    KEPT.with(|k| *k.borrow_mut() = Some(p.clone()));
    Ok((p, false))
}

/// 輸出流剛開始的 0.2～0.4 秒，裝置還沒真的出聲、位置卻照常往前推，之後才一段一段拉回來
/// （Android 平板量到合計 −72～−195 ms）。照真正的 App 的做法：輸出流先空轉一下再播。回傳的計時器要留著。
pub(crate) fn start_warm(
    presenter: SharedPresenter,
    player: Rc<Player>,
    now: impl Fn() -> f64 + 'static,
    reused: bool,
) -> Started {
    let bridge = report_to_overlay(player.clone());
    let warm = slint::Timer::default();
    // 沿用上一輪的輸出流（[`player_for`]）時它一直在跑，不必再空轉
    let wait = if reused { 0 } else { WARMUP_MS };
    warm.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(wait),
        move || {
            // 換語言重建的這一輪：同一首就回到原來的位置，原本暫停就停著
            let at = CONTINUE_AT
                .with(|c| c.borrow_mut().take())
                .filter(|(song, ..)| is_this_song(song));
            let mut p = presenter.borrow_mut();
            if let Some((_, frame, playing)) = at {
                player.send(Command::Seek(frame.max(0.0) as u64));
                let s = p.follower.seek(player.clock().frame_to_ms(frame), now());
                p.apply(Some(s));
                if !playing {
                    crate::say!("接著原來的位置（暫停中）");
                    return;
                }
            }
            player.send(Command::Play);
            let s = p.follower.set_state(State::Play, now());
            p.apply(s);
            if reused {
                crate::say!("開始播放（沿用輸出流）");
            } else {
                crate::say!("開始播放（輸出流先空轉 {WARMUP_MS} ms）");
            }
        },
    );
    Started {
        _warm: warm,
        _bridge: bridge,
    }
}

/// [`start_warm`] 開的計時器（跟著示範的一輪活著）。
pub(crate) struct Started {
    _warm: slint::Timer,
    _bridge: slint::Timer,
}

/// APK 裡的授權清單（`tools/third_party.py --android` 產生、`android/build.sh` 放進去）；沒有附時 None。
fn read_licenses(app: &slint::android::AndroidApp) -> Option<Vec<u8>> {
    use std::io::Read;
    const MAX: u64 = 64 << 20;
    let mut a = app.asset_manager().open(c"licenses/licenses.json")?;
    let mut v = Vec::new();
    (&mut a).take(MAX + 1).read_to_end(&mut v).ok()?;
    (v.len() as u64 <= MAX).then_some(v)
}

/// 明體包：新版的 APK 附在 `assets/fontpack/mincho/`（壓縮），
/// 第一次啟動在背景複製到 App 資料夾的 `fontpack/mincho/`、之後從那裡讀。可以中斷續做：每個檔照清單的大小與 SHA-256
/// 核對後才整檔換上（沙箱的暫存檔＋改名），核對過的記在 `installed.json`；空間不夠就不複製、用系統字型，提示一次。
#[cfg(feature = "app-next")]
pub(crate) mod fontpack {
    use std::io::Read;
    use std::path::Path;

    const ASSET_DIR: &str = "fontpack/mincho";
    const DEST: &str = super::FONTPACK_DIR;
    /// 複製後至少還要留多少空間（位元組）
    const MARGIN: u64 = 64 << 20;

    #[derive(serde::Deserialize)]
    struct Manifest {
        files: Vec<Entry>,
    }
    #[derive(serde::Deserialize, Clone)]
    struct Entry {
        name: String,
        bytes: u64,
        sha256: String,
    }

    /// 已核對過的檔（名稱 → SHA-256）。
    fn installed(dest: &Path) -> std::collections::HashMap<String, String> {
        karastella_core::sandbox::read_any(&dest.join("installed.json"), 1 << 16)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// 裝好（第一次才複製；之後只核對）並註冊。在畫面建起來之前做：字型要先註冊，畫面套用字型表時才找得到
    /// （Android 平板：原本在背景做，註冊比畫面晚、第一首照樣是系統字型）。Android 的入口在原生的執行緒上，
    /// 不是 Java 的畫面執行緒，等複製不會讓系統判定沒有回應；第一次約 1.5 秒（Android 平板，147 MB）。
    pub(crate) fn ensure(app: &slint::android::AndroidApp, dir: &Path) {
        let t0 = std::time::Instant::now();
        match install(app, dir) {
            Ok((copied, n, mb)) => {
                crate::say!(
                    "明體包：{n} 個檔就緒（這次複製 {copied} 個、{mb} MB，{:.1} 秒）",
                    t0.elapsed().as_secs_f64()
                );
                let fams = register(dir);
                crate::say!("明體包：註冊 {} 個字型家族", fams.len());
            }
            Err(e) => {
                // 沒有明體包（無字型包版、空間不夠）：沒設字型風格時預設系統字型（PV-415）
                karastella_view::fonts::set_available_packs(false, false);
                crate::say!("明體包：沒有裝（{e}）；先用系統字型");
            }
        }
    }

    fn install(
        app: &slint::android::AndroidApp,
        dir: &Path,
    ) -> Result<(usize, usize, u64), String> {
        let am = app.asset_manager();
        // APK 裡的檔整個讀進來（最多 max 位元組；超過＝不收）
        let read = |name: &str, max: u64| -> Option<Vec<u8>> {
            let c = std::ffi::CString::new(format!("{ASSET_DIR}/{name}")).ok()?;
            let mut a = am.open(&c)?;
            let mut v = Vec::new();
            (&mut a).take(max + 1).read_to_end(&mut v).ok()?;
            (v.len() as u64 <= max).then_some(v)
        };
        let man: Manifest = read("manifest.json", 1 << 20)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or("APK 裡沒有明體包")?;
        let sb = karastella_core::sandbox::Sandbox::open(dir, &Default::default())
            .map_err(|e| e.code.to_string())?;
        let dest = dir.join(DEST);
        sb.create_dir_all(&dest).map_err(|e| e.code.to_string())?;
        let mut done = installed(&dest);
        let todo: Vec<Entry> = man
            .files
            .iter()
            .filter(|f| {
                done.get(&f.name) != Some(&f.sha256)
                    || std::fs::metadata(dest.join(&f.name)).map(|m| m.len()).ok() != Some(f.bytes)
            })
            .cloned()
            .collect();
        let need: u64 = todo.iter().map(|f| f.bytes).sum();
        if need > 0
            && let Some(free) = crate::intent::free_bytes()
            && free < need + MARGIN
        {
            notify_no_space(dir, need);
            return Err(format!(
                "空間不夠：要 {} MB、剩 {} MB",
                need >> 20,
                free >> 20
            ));
        }
        for f in &todo {
            let bytes = read(&f.name, f.bytes).ok_or_else(|| format!("讀不到 {}", f.name))?;
            if bytes.len() as u64 != f.bytes {
                return Err(format!("{} 的大小不對", f.name));
            }
            let sum = karastella_core::project::audio::sha256_hex(&bytes, &mut |_| true)
                .unwrap_or_default();
            if !sum.eq_ignore_ascii_case(&f.sha256) {
                return Err(format!("{} 的雜湊不對", f.name));
            }
            sb.write_atomic(&dest.join(&f.name), &bytes)
                .map_err(|e| e.code.to_string())?;
            done.insert(f.name.clone(), f.sha256.clone());
            let j = serde_json::to_vec(&done).unwrap_or_default();
            sb.write_atomic(&dest.join("installed.json"), &j)
                .map_err(|e| e.code.to_string())?;
        }
        Ok((todo.len(), man.files.len(), need >> 20))
    }

    /// 空間不夠：提示一次（記在 App 資料夾的 `fontpack/nospace`）。
    fn notify_no_space(dir: &Path, need: u64) {
        let mark = dir.join("fontpack").join("nospace");
        if mark.exists() {
            return;
        }
        if let Ok(sb) = karastella_core::sandbox::Sandbox::open(dir, &Default::default()) {
            let _ = sb.write_atomic(&mark, b"1");
        }
        crate::intent::toast(&crate::tf(
            "TapTablet",
            "儲存空間不足，暫不複製明體字型（約 {0} MB），改用系統字型。釋出空間後重新啟動 App，將再次嘗試。",
            &[&(need >> 20).to_string()],
        ));
    }

    /// 登記明體包的字型（主 App 與浮動歌詞的行程各叫一次；沒裝好時什麼都不做）。回登記了的字型家族。
    pub(crate) fn register(dir: &Path) -> Vec<String> {
        use karastella_view::fonts::{Style, pack_families};
        let f = crate::android::register_user_fonts(dir);
        let ja = pack_families(Style::Mincho, karastella_core::fontrun::Font::Ja);
        // 登記到了＝明體包可用（PV-415；黑體包 Android 還沒附）
        karastella_view::fonts::set_available_packs(
            ja.iter()
                .any(|x| f.iter().any(|y| y == x) || crate::fontlibrary::present(x)),
            false,
        );
        f
    }
}

/// Studio 的讀音自動推測的辭典（design/auto-reading §2.6）：APK 附在 `assets/dictionary/`
/// （`android/build.sh` 照 SHA256SUMS 放），第一次啟動在背景複製到 App 資料夾的 `dictionary/`，之後只核對。每個檔照
/// SHA256SUMS 核對後才整檔換上（沙箱的暫存檔＋改名），核對過的記在 `installed.json`；可以中斷續做。空間不夠就不複製
/// （Studio 的自動推測讀音會說辭典不完整）。全部就緒才把位置交給 Studio（`studio_autoread::set_dictionary_dir`）；
/// 載入時核心照樣再核對一次雜湊。
#[cfg(feature = "android-studio")]
pub(crate) mod dictionary {
    use std::io::Read;
    use std::path::{Path, PathBuf};

    const ASSET_DIR: &str = "dictionary";
    const DEST: &str = "dictionary";
    /// 一個檔的上限（核心的上限同 64 MiB）
    const MAX_FILE: u64 = 64 << 20;
    /// 複製後至少還要留多少空間（位元組）
    const MARGIN: u64 = 64 << 20;

    pub(crate) fn ensure_background(app: slint::android::AndroidApp, dir: PathBuf) {
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            match install(&app, &dir) {
                Ok((copied, n, mb)) => {
                    crate::say!(
                        "辭典：{n} 個檔就緒（這次複製 {copied} 個、{mb} MB，{:.1} 秒）",
                        t0.elapsed().as_secs_f64()
                    );
                    crate::studio_autoread::set_dictionary_dir(dir.join(DEST));
                }
                Err(e) => crate::say!("辭典：沒有裝（{e}）"),
            }
        });
    }

    fn installed(dest: &Path) -> std::collections::HashMap<String, String> {
        karastella_core::sandbox::read_any(&dest.join("installed.json"), 1 << 16)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn install(
        app: &slint::android::AndroidApp,
        dir: &Path,
    ) -> Result<(usize, usize, u64), String> {
        let am = app.asset_manager();
        let read = |name: &str, max: u64| -> Option<Vec<u8>> {
            let c = std::ffi::CString::new(format!("{ASSET_DIR}/{name}")).ok()?;
            let mut a = am.open(&c)?;
            let mut v = Vec::new();
            (&mut a).take(max + 1).read_to_end(&mut v).ok()?;
            (v.len() as u64 <= max).then_some(v)
        };
        let sums = read("SHA256SUMS", 1 << 16).ok_or("APK 裡沒有辭典")?;
        let sums_text = String::from_utf8(sums.clone()).map_err(|_| "SHA256SUMS 不是 UTF-8")?;
        let mut list = Vec::new();
        for line in sums_text.lines().filter(|l| !l.trim().is_empty()) {
            let (h, rel) = line.split_once("  ").ok_or("SHA256SUMS 看不懂")?;
            let rel = rel.trim();
            if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|x| x == "..") {
                return Err(format!("SHA256SUMS 有不該有的路徑：{rel}"));
            }
            list.push((h.trim().to_ascii_lowercase(), rel.to_string()));
        }
        let sb = karastella_core::sandbox::Sandbox::open(dir, &Default::default())
            .map_err(|e| e.code.to_string())?;
        let dest = dir.join(DEST);
        sb.create_dir_all(&dest).map_err(|e| e.code.to_string())?;
        let mut done = installed(&dest);
        let todo: Vec<&(String, String)> = list
            .iter()
            .filter(|(h, rel)| done.get(rel) != Some(h) || !dest.join(rel).is_file())
            .collect();
        // 要複製多少：照 APK 裡的檔逐一量（AssetManager 給得到長度）
        let mut need = 0u64;
        for (_, rel) in &todo {
            let c = std::ffi::CString::new(format!("{ASSET_DIR}/{rel}")).map_err(|_| "檔名不對")?;
            need += am.open(&c).map_or(0, |a| a.length() as u64);
        }
        if need > 0
            && let Some(free) = crate::intent::free_bytes()
            && free < need + MARGIN
        {
            return Err(format!(
                "空間不夠：要 {} MB、剩 {} MB",
                need >> 20,
                free >> 20
            ));
        }
        for (want, rel) in &todo {
            let bytes = read(rel, MAX_FILE).ok_or_else(|| format!("讀不到 {rel}"))?;
            let sum = karastella_core::project::audio::sha256_hex(&bytes, &mut |_| true)
                .unwrap_or_default();
            if !sum.eq_ignore_ascii_case(want) {
                return Err(format!("{rel} 的雜湊不對"));
            }
            let target = dest.join(rel);
            if let Some(parent) = target.parent() {
                sb.create_dir_all(parent).map_err(|e| e.code.to_string())?;
            }
            sb.write_atomic(&target, &bytes)
                .map_err(|e| e.code.to_string())?;
            done.insert(rel.clone(), want.clone());
            let j = serde_json::to_vec(&done).unwrap_or_default();
            sb.write_atomic(&dest.join("installed.json"), &j)
                .map_err(|e| e.code.to_string())?;
        }
        // 清單最後寫（核心照它核對）
        sb.write_atomic(&dest.join("SHA256SUMS"), &sums)
            .map_err(|e| e.code.to_string())?;
        Ok((todo.len(), list.len(), need >> 20))
    }
}

/// 新版：找這個音檔的歌詞，照浮動歌詞同一套歌詞探索（設定的歌詞資料夾、所有檔案存取權開著時的 karastella_lyrics、
/// 同步來的 lyrics/、模糊比對；`dir`＝App 資料夾）＋「改選歌詞」記住的那一份（records/audio.json）。
/// 播放器與浮動歌詞因此看到同一份歌詞（tablet-adaptation：一比一）。
#[cfg(feature = "app-next")]
pub(crate) fn find_lyrics_full(
    audio: &std::path::Path,
    dir: &std::path::Path,
) -> Option<crate::song::Found> {
    // 換歌的路上：先用現成的索引，找不到才重建一次（剛加進來的歌詞）
    let mut f = LyricFinder::new(dir, crate::lyric_index::latest);
    f.find(audio).or_else(|| {
        f.index = crate::lyric_index::fresh(&f.dopts);
        f.find(audio)
    })
}

/// 同一套設定與索引找好幾首的歌詞（一首一首重讀設定、重建索引會非常慢）。
#[cfg(feature = "app-next")]
pub(crate) struct LyricFinder {
    /// 每首記住的設定（「改選歌詞」）：建的時候讀一次，一批歌共用
    records: karastella_core::settings::files::Records,
    dopts: karastella_core::discovery::Options,
    index: std::sync::Arc<karastella_core::discovery::Index>,
}

#[cfg(feature = "app-next")]
impl LyricFinder {
    /// `index`：[`crate::lyric_index::fresh`]（背景）或 `latest`。
    pub(crate) fn new(
        dir: &std::path::Path,
        index: fn(
            &karastella_core::discovery::Options,
        ) -> std::sync::Arc<karastella_core::discovery::Index>,
    ) -> LyricFinder {
        let cd = karastella_core::sandbox::ConfigDir::open(dir, false).ok();
        let layer = cd
            .as_ref()
            .map(|d| karastella_core::settings::store::load(d).layer);
        let dopts = crate::android_overlay::discovery_for(dir, layer.as_ref());
        let index = index(&dopts);
        LyricFinder {
            records: cd
                .as_ref()
                .map(|d| {
                    use karastella_core::settings::files::{RecordKind, load_records};
                    load_records(d, RecordKind::Audio)
                })
                .unwrap_or_default(),
            dopts,
            index,
        }
    }

    /// 這首的候選（記住的那一份排第一）。
    pub(crate) fn candidates(
        &self,
        audio: &std::path::Path,
    ) -> Vec<karastella_core::discovery::Candidate> {
        let song = karastella_core::discovery::Song {
            path: Some(audio.to_string_lossy().into_owned()),
            ..karastella_core::discovery::Song::default()
        };
        let chosen = crate::songlyrics::chosen_in(&self.records, &song);
        crate::song::candidates(&song, &self.dopts, &self.index, chosen.as_ref())
    }

    /// 這首改選了內嵌在音檔裡的歌詞嗎。
    pub(crate) fn chose_embedded(&self, audio: &std::path::Path) -> bool {
        let song = karastella_core::discovery::Song {
            path: Some(audio.to_string_lossy().into_owned()),
            ..karastella_core::discovery::Song::default()
        };
        crate::songlyrics::chosen_in(&self.records, &song)
            .is_some_and(|c| c.path.is_none() && c.layer == "embedded")
    }

    pub(crate) fn find(&self, audio: &std::path::Path) -> Option<crate::song::Found> {
        self.candidates(audio)
            .iter()
            .find_map(crate::song::read_candidate)
    }
}

/// 這一輪在播的音檔（App 資料夾裡的路徑；浮動歌詞照它找同名歌詞）。
static AUDIO: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn set_audio(path: Option<String>) {
    if let Ok(mut a) = AUDIO.lock() {
        *a = path;
    }
}

/// 這一輪在播的音檔（新版的播放器畫面用；player_ui）。
#[cfg(feature = "app-next")]
pub(crate) fn audio() -> Option<String> {
    AUDIO.lock().ok().and_then(|a| a.clone())
}

/// 浮動歌詞開著時，把這個播放器當成 player-bridge 的播放器外掛（`hello.player`＝kotonoha）每 50 ms 報給
/// 浮動歌詞的行程（`bridge_client`）。浮動歌詞關掉時送 bye、斷線。回傳的計時器要留著。
fn report_to_overlay(player: Rc<Player>) -> slint::Timer {
    let name = karastella_shell::bridge::pipe_name().unwrap_or_default();
    let link = RefCell::new(crate::bridge_client::Link::new(name));
    let reporter = RefCell::new(crate::bridge_client::Reporter::for_player(
        crate::demo::APP_PLAYER,
    ));
    let on = std::cell::Cell::new(false);
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            if !floating() {
                if on.replace(false) {
                    link.borrow_mut().close();
                    crate::say!("浮動歌詞：不再回報播放器");
                }
                return;
            }
            let pos = player.position();
            let snap = crate::bridge_client::Snapshot {
                path: AUDIO.lock().ok().and_then(|a| a.clone()),
                title: None,
                artist: None,
                duration_ms: None,
                playing: pos.is_some_and(|p| p.playing),
                pos_ms: pos.map_or(0, |p| player.clock().frame_to_ms(p.frame).max(0.0) as u64),
                rate: pos.map(|p| p.rate),
            };
            let connected = link.borrow_mut().pump(
                &mut reporter.borrow_mut(),
                karastella_shell::mono_ms(),
                &snap,
            );
            if connected && !on.replace(true) {
                crate::say!("浮動歌詞：播放器連上了");
            }
        },
    );
    timer
}
