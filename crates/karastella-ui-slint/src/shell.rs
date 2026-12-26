//! 平台外殼：Studio 用到、各平台做法不同的小事（design/tablet-adaptation §9 A-2）。
//!
//! - Windows：照舊呼叫 `karastella-shell`，行為和以前一模一樣。
//! - Android：剪貼簿經 `KarastellaActivity`（系統剪貼簿只放文字；Studio 自己的格式〔整段單位的 JSON〕記在這個行程裡，
//!   剪貼簿的文字沒被別人換掉時才拿得回來）；開資料夾沒有對應（回 false）。訊息框（錯誤、警告、說明、
//!   「要儲存變更嗎？」、確認）畫在畫面上（[`on_screen`]）；沒有 Studio 畫面的建置照舊寫進記錄＋短訊息。
//! - 要停下來等回答的（問答、開檔／存檔／選資料夾）用「問完再接著做」的版本（`…_then`）。

#[cfg(any(target_os = "android", kt_studio_ui))]
use std::cell::RefCell;

#[cfg(target_os = "android")]
thread_local! {
    /// 上一次放進剪貼簿的文字與 Studio 自己的格式（MIME, 位元組）
    static CLIP: RefCell<Option<(String, Vec<(String, Vec<u8>)>)>> = const { RefCell::new(None) };
}

#[cfg(kt_studio_ui)]
thread_local! {
    /// 開著的畫面上訊息框（編號, 元件）：疊只記弱參照，這裡留住到按下去為止
    static OPEN: RefCell<Vec<(u64, crate::StudioMessage)>> = const { RefCell::new(Vec::new()) };
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// 訊息框的圖示（[`on_screen`]）
#[cfg(kt_studio_ui)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Question = 0,
    Warning = 1,
    Error = 2,
    Info = 3,
}

/// 畫在畫面上的訊息框（design/tablet-adaptation §9 A-3b；單一視窗疊上去，和其他對話框同一個樣子）。
///
/// `buttons` 由左到右，第 0 個是取消那一類（Esc、返回鍵、✕ 都當它）；`primary` 是強調色的主要動作，`default` 是 Enter，
/// `danger` 時主要動作用警告色。按下去後先關掉框、再呼叫 `then`（拿到按了第幾個），所以 `then` 裡可以接著開別的對話框。
/// 框建不起來（例：還沒有任何畫面）時寫進記錄＋短訊息，當成按了第 0 個。
#[cfg(kt_studio_ui)]
#[allow(clippy::too_many_arguments)]
pub fn on_screen(
    kind: Kind,
    title: &str,
    text: &str,
    buttons: &[String],
    primary: usize,
    default: usize,
    danger: bool,
    then: impl FnOnce(usize) + 'static,
) {
    use slint::ComponentHandle;
    use std::rc::Rc;
    let shown = crate::StudioMessage::new().ok().and_then(|dlg| {
        let idx = |n: usize| i32::try_from(n).unwrap_or(0);
        dlg.set_window_title(title.into());
        dlg.set_kind(kind as i32);
        dlg.set_body(text.into());
        let labels: Vec<slint::SharedString> = buttons.iter().map(|b| b.as_str().into()).collect();
        dlg.set_buttons(Rc::new(slint::VecModel::from(labels)).into());
        dlg.set_primary(idx(primary));
        dlg.set_default_index(idx(default));
        dlg.set_danger(danger);
        crate::window_stack::show(&dlg).ok().map(|()| {
            dlg.invoke_take_focus();
            dlg
        })
    });
    let Some(dlg) = shown else {
        crate::say!("{title}：{text}");
        #[cfg(target_os = "android")]
        crate::intent::toast(text);
        then(0);
        return;
    };
    let id = NEXT.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    });
    // 放掉留住的元件：等這一輪事件處理完再放（不在它自己的回呼裡丟掉最後一份參照）
    let release = move || {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            OPEN.with(|o| o.borrow_mut().retain(|(i, _)| *i != id));
        });
    };
    type Then = Rc<RefCell<Option<Box<dyn FnOnce(usize)>>>>;
    let then: Then = Rc::new(RefCell::new(Some(Box::new(then))));
    {
        let (wk, then) = (dlg.as_weak(), then.clone());
        dlg.on_chosen(move |i| {
            let Some(f) = then.borrow_mut().take() else {
                return;
            };
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            release();
            f(usize::try_from(i).unwrap_or(0));
        });
    }
    crate::window_stack::on_close(&dlg, move || {
        // ✕、返回鍵＝第 0 個；關掉這一層之後才接著做
        if let Some(f) = then.borrow_mut().take() {
            release();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || f(0));
        }
        slint::CloseRequestResponse::HideWindow
    });
    OPEN.with(|o| o.borrow_mut().push((id, dlg)));
}

/// 按鈕的字（Message 情境，tr_android.rs）
#[cfg(all(target_os = "android", any(kt_studio_ui, feature = "app-next")))]
fn msg_label(s: &str) -> String {
    crate::tc("Message", "", s)
}

/// 剪貼簿放一段文字。成功回 true。
#[must_use]
pub fn set_clipboard_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        karastella_shell::winutil::set_clipboard_text(text)
    }
    #[cfg(not(windows))]
    {
        set_clipboard(text, &[])
    }
}

/// 剪貼簿放文字＋幾份自訂格式（MIME 型別, 位元組；和 Qt 版同一個格式名稱）。成功回 true。
#[must_use]
pub fn set_clipboard(text: &str, extra: &[(&str, &[u8])]) -> bool {
    #[cfg(windows)]
    {
        karastella_shell::winutil::set_clipboard(text, extra)
    }
    #[cfg(target_os = "android")]
    {
        let ok = crate::intent::set_clip_text(text);
        CLIP.with(|c| {
            *c.borrow_mut() = ok.then(|| {
                (
                    text.to_owned(),
                    extra
                        .iter()
                        .map(|(m, b)| ((*m).to_owned(), b.to_vec()))
                        .collect(),
                )
            });
        });
        ok
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = (text, extra);
        false
    }
}

/// 剪貼簿的文字；沒有回 None。
#[must_use]
pub fn get_clipboard_text() -> Option<String> {
    #[cfg(windows)]
    {
        karastella_shell::winutil::get_clipboard_text()
    }
    #[cfg(target_os = "android")]
    {
        crate::intent::clip_text()
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        None
    }
}

/// 剪貼簿裡某一份自訂格式的位元組；沒有回 None。
#[must_use]
pub fn get_clipboard_bytes(mime: &str) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        karastella_shell::winutil::get_clipboard_bytes(mime)
    }
    #[cfg(target_os = "android")]
    {
        // 系統剪貼簿的文字還是我們放的那一份，才拿得回自己的格式（別的 App 複製過就不算）
        let now = crate::intent::clip_text()?;
        CLIP.with(|c| {
            let c = c.borrow();
            let (text, extra) = c.as_ref()?;
            if *text != now {
                return None;
            }
            extra
                .iter()
                .find(|(m, _)| m == mime)
                .map(|(_, b)| b.clone())
        })
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = mime;
        None
    }
}

/// 用瀏覽器打開使用手冊的網頁（[`crate::notices::manual_page`]）。回傳有沒有開起來。
#[cfg_attr(not(windows), allow(unused_variables))]
#[must_use]
pub fn open_page(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        karastella_shell::winutil::open_page(path)
    }
    #[cfg(not(windows))]
    false
}

/// 在檔案總管打開資料夾（Android：系統的檔案 App；App 自己的資料夾系統不讓它看）。成功回 true。
#[must_use]
pub fn open_folder(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        karastella_shell::winutil::open_folder(path)
    }
    #[cfg(target_os = "android")]
    {
        crate::intent::open_folder(path)
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = path;
        false
    }
}

/// 系統的對話框要掛在哪個視窗上：現在最上面的那一個（沒有、或其他平台是 0）。
#[must_use]
pub fn dialog_owner() -> isize {
    #[cfg(windows)]
    {
        karastella_shell::alert::owner()
    }
    #[cfg(not(windows))]
    0
}

/// 呼叫的那一方給的視窗；沒給（0）時是現在最上面的。
#[cfg(windows)]
fn owner_or_top(owner: isize) -> isize {
    if owner == 0 { dialog_owner() } else { owner }
}

/// 不用回答的訊息框：錯誤。
pub fn error_box(title: &str, text: &str) {
    if quiet(title, text) {
        return;
    }
    #[cfg(windows)]
    karastella_shell::alert::error_box(title, text);
    #[cfg(not(windows))]
    notify(2, title, text);
}

/// 測試（指定了未存變更的答案）時設起來：訊息框只印在主控台，不跳出來等人按。
pub static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn quiet(title: &str, text: &str) -> bool {
    let q = QUIET.load(std::sync::atomic::Ordering::Relaxed);
    if q {
        println!("訊息框：{title}：{text}");
    }
    q
}

/// 告訴開著的桌面歌詞重讀（Qt 版 `messages.notify_lyrics`）：`config`＝設定、`records`＝這首記住的設定、`workdir`＝工作目錄。
/// 沒在執行就略過，不啟動它。測試（[`QUIET`]、[`crate::NO_SHELL_OPEN`]）時只印出來。
pub fn notify_lyrics(what: &str) {
    use std::sync::atomic::Ordering::Relaxed;
    let test = QUIET.load(Relaxed) || crate::NO_SHELL_OPEN.load(Relaxed);
    if test {
        println!("告訴桌面歌詞重讀（測試，不送）：{what}");
    }
    #[cfg(windows)]
    if !test {
        let m = karastella_shell::instance::Message::SettingsChanged(what.to_string());
        if m.valid() {
            let _ = karastella_shell::instance::send("lyrics", &m, std::time::Duration::ZERO);
        }
    }
}

/// 不用回答的訊息框：警告。
pub fn warning_box(title: &str, text: &str) {
    if quiet(title, text) {
        return;
    }
    #[cfg(windows)]
    karastella_shell::alert::warning_box(title, text);
    #[cfg(not(windows))]
    notify(1, title, text);
}

/// 不用回答的訊息框：說明。
pub fn info_box(title: &str, text: &str) {
    if quiet(title, text) {
        return;
    }
    #[cfg(windows)]
    karastella_shell::alert::info_box(title, text);
    #[cfg(not(windows))]
    notify(3, title, text);
}

/// 不用回答的訊息框（1 警告、2 錯誤、3 說明）：Android 的 Studio 畫在畫面上、只有「確定」；其餘寫進記錄＋短訊息。
#[cfg(not(windows))]
fn notify(kind: u8, title: &str, text: &str) {
    #[cfg(all(target_os = "android", kt_studio_ui))]
    {
        let kind = match kind {
            1 => Kind::Warning,
            2 => Kind::Error,
            _ => Kind::Info,
        };
        on_screen(kind, title, text, &[msg_label("確定")], 0, 0, false, |_| {});
    }
    #[cfg(not(all(target_os = "android", kt_studio_ui)))]
    {
        let _ = kind;
        note(title, text);
    }
}

/// 有沒有人看得到標準錯誤（沒有時桌面才跳訊息框；Android 一律寫進記錄）。
#[must_use]
pub fn has_stderr() -> bool {
    #[cfg(windows)]
    {
        karastella_shell::alert::has_stderr()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(not(windows))]
fn note(title: &str, text: &str) {
    crate::say!("{title}：{text}");
    #[cfg(target_os = "android")]
    crate::intent::toast(text);
}

/// 有未存變更時的回答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// 先儲存
    Save,
    /// 不儲存，接著做
    Discard,
    Cancel,
}

/// 詢問框裡「取消」那個按鈕的字。
#[cfg(windows)]
fn cancel_label() -> String {
    crate::tc("Document", "", "取消")
}

/// 問要不要做一件事，等到回答才回來；按了 `act`（按鈕直接寫的動作，例：「取代(&R)」）回 true，預設是取消（dialogs §1）。
/// Android 要用 [`confirm_then`]（在畫面上問、問完再接著做）；這裡一律當「取消」。
#[must_use]
pub fn confirm(title: &str, text: &str, act: &str) -> bool {
    if quiet(title, text) {
        return false;
    }
    #[cfg(windows)]
    {
        karastella_shell::alert::confirm(title, text, act, &cancel_label())
    }
    #[cfg(not(windows))]
    {
        let _ = act;
        note(title, text);
        false
    }
}

/// 有未存變更時先問要不要儲存（dialogs §2），問完再接著做：按鈕是 `save`、`discard`（直接寫動作）與取消，預設是儲存。
/// PC 上當場跳作業系統的對話框、當場呼叫 `then`；Android 的 Studio 畫在畫面上（[`on_screen`]），按下去才呼叫。
/// **一律要問**：從主控台開的也跳（自動化測試由呼叫端給定答案）。
pub fn ask_save_then(
    title: &str,
    text: &str,
    save: &str,
    discard: &str,
    then: impl FnOnce(Answer) + 'static,
) {
    #[cfg(all(target_os = "android", kt_studio_ui))]
    {
        let b = [msg_label("取消"), crate::plain(discard), crate::plain(save)];
        on_screen(Kind::Warning, title, text, &b, 2, 2, false, move |i| {
            then(match i {
                2 => Answer::Save,
                1 => Answer::Discard,
                _ => Answer::Cancel,
            });
        });
    }
    #[cfg(windows)]
    then(
        match karastella_shell::alert::ask(title, text, &[save, discard, &cancel_label()], 0) {
            Some(0) => Answer::Save,
            Some(_) => Answer::Discard,
            None => Answer::Cancel,
        },
    );
    #[cfg(not(any(windows, all(target_os = "android", kt_studio_ui))))]
    {
        let _ = (save, discard);
        note(title, text);
        then(Answer::Cancel);
    }
}

/// 另存新檔，選完再接著做（`then` 拿到選的位置；取消或不支援是 None）。PC 上當場跳對話框、當場呼叫；
/// Android 只能存進工作目錄（沙箱），所以在畫面上問檔名（`options.common.folder` 是工作目錄）。
#[cfg(windows)]
pub fn save_file_then(
    owner: isize,
    options: &karastella_shell::SaveOptions,
    then: impl FnOnce(Option<karastella_shell::Saved>) + 'static,
) {
    let owner = owner_or_top(owner);
    then(karastella_shell::save_file(owner, options).ok().flatten());
}

#[cfg(target_os = "android")]
pub fn save_file_then(
    _owner: isize,
    options: &karastella_shell::SaveOptions,
    then: impl FnOnce(Option<karastella_shell::Saved>) + 'static,
) {
    #[cfg(kt_studio_ui)]
    ask_name(options, Box::new(then));
    #[cfg(not(kt_studio_ui))]
    {
        let _ = options;
        then(None);
    }
}

/// 輸入的檔名 → 要存的位置：頭尾空白去掉、沒寫副檔名時補上預設的；不能當檔名時 None。
#[cfg(any(test, target_os = "android"))]
fn save_target(
    folder: &std::path::Path,
    typed: &str,
    ext: Option<&str>,
) -> Option<std::path::PathBuf> {
    let mut name = typed.trim().to_string();
    if let Some(e) = ext
        && !name
            .to_lowercase()
            .ends_with(&format!(".{}", e.to_lowercase()))
    {
        name = format!("{name}.{e}");
    }
    let stem_empty = typed.trim().trim_matches('.').is_empty();
    (!stem_empty
        && karastella_core::sandbox::check_name(&name).is_ok()
        && karastella_core::sandbox::check_new_name(&name).is_ok())
    .then(|| folder.join(name))
}

#[cfg(all(target_os = "android", kt_studio_ui))]
thread_local! {
    /// 開著的檔名對話框（疊只記弱參照，這裡留住到關掉為止）
    static NAMING: RefCell<Option<crate::StudioNameDialog>> = const { RefCell::new(None) };
}

/// Android 的「另存新檔」：在畫面上問檔名；已經有同名的檔時照 `overwrite_prompt` 先問要不要取代。
#[cfg(all(target_os = "android", kt_studio_ui))]
fn ask_name(
    options: &karastella_shell::SaveOptions,
    then: Box<dyn FnOnce(Option<karastella_shell::Saved>)>,
) {
    use slint::ComponentHandle;
    use std::rc::Rc;
    let (Some(folder), Ok(dlg)) = (
        options.common.folder.clone(),
        crate::StudioNameDialog::new(),
    ) else {
        then(None);
        return;
    };
    let title = options.common.title.clone().unwrap_or_default();
    dlg.set_window_title(title.as_str().into());
    dlg.set_label(msg_label("檔名（儲存至工作目錄）：").into());
    dlg.set_value(options.file_name.clone().unwrap_or_default().into());
    dlg.set_ok_text(msg_label("儲存").into());
    dlg.set_cancel_text(msg_label("取消").into());
    if let Some((text, on)) = &options.check {
        dlg.set_check_text(text.as_str().into());
        dlg.set_checked(*on);
    }
    let then = Rc::new(RefCell::new(Some(then)));
    // 關掉對話框、把結果交出去（只交一次）；元件等這一輪事件處理完再放
    let finish = {
        let (wk, then) = (dlg.as_weak(), then.clone());
        Rc::new(move |saved: Option<std::path::PathBuf>| {
            let Some(f) = then.borrow_mut().take() else {
                return;
            };
            let checked = wk.upgrade().is_some_and(|d| {
                let _ = crate::window_stack::hide(&d);
                d.get_checked()
            });
            slint::Timer::single_shot(std::time::Duration::ZERO, || {
                NAMING.with(|n| *n.borrow_mut() = None);
            });
            f(saved.map(|path| karastella_shell::Saved {
                path,
                filter_index: 0,
                checked,
            }));
        })
    };
    {
        let (wk, finish) = (dlg.as_weak(), finish.clone());
        let (ext, prompt) = (options.default_extension.clone(), options.overwrite_prompt);
        dlg.on_ok(move || {
            let Some(d) = wk.upgrade() else { return };
            let Some(path) = save_target(&folder, &d.get_value(), ext.as_deref()) else {
                warning_box(&title, &msg_label("此名稱無法作為檔名，請使用其他名稱。"));
                return;
            };
            if prompt && path.exists() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let text =
                    crate::tc("Export", "", "{0} 已經存在，要取代嗎？").replace("{0}", &name);
                let finish = finish.clone();
                let act = crate::tc("Export", "", "取代(&R)");
                confirm_then(&title, &text, &act, move |yes| {
                    if yes {
                        finish(Some(path));
                    }
                });
            } else {
                finish(Some(path));
            }
        });
    }
    {
        let finish = finish.clone();
        dlg.on_cancel(move || finish(None));
    }
    crate::window_stack::on_close(&dlg, move || {
        finish(None);
        slint::CloseRequestResponse::KeepWindowShown
    });
    if crate::window_stack::show(&dlg).is_ok() {
        NAMING.with(|n| *n.borrow_mut() = Some(dlg));
    } else if let Some(f) = then.borrow_mut().take() {
        f(None);
    }
}

/// 問要不要做一件事，問完再接著做（`then` 拿到有沒有按 `act`）。按鈕直接寫動作（例：「取代(&R)」），Enter 的預設是取消
/// （dialogs §1）。PC 上當場跳、當場呼叫；Android 的 Studio 畫在畫面上。
pub fn confirm_then(title: &str, text: &str, act: &str, then: impl FnOnce(bool) + 'static) {
    #[cfg(all(target_os = "android", kt_studio_ui))]
    {
        let b = [msg_label("取消"), crate::plain(act)];
        on_screen(Kind::Warning, title, text, &b, 1, 0, false, move |i| {
            then(i == 1)
        });
    }
    #[cfg(not(all(target_os = "android", kt_studio_ui)))]
    then(confirm(title, text, act));
}

/// 同 [`confirm_then`]，但從主控台開、接了管道時也跳框（自動化測試由呼叫端給定答案）。
pub fn must_confirm_then(title: &str, text: &str, act: &str, then: impl FnOnce(bool) + 'static) {
    #[cfg(windows)]
    if !quiet(title, text) {
        then(karastella_shell::alert::ask(title, text, &[act, &cancel_label()], 1) == Some(0));
        return;
    }
    confirm_then(title, text, act, then);
}

/// 開啟檔案，選完再接著做（`then` 拿到選的檔；取消或不支援是空的）。PC 上當場跳、當場呼叫；
/// Android 叫出系統的選檔畫面（它不分副檔名，所以要一個檔時拿第一個，格式由開檔那邊判斷）。
#[cfg(any(windows, target_os = "android"))]
pub fn open_files_then(
    owner: isize,
    options: &karastella_shell::OpenOptions,
    then: impl FnOnce(Vec<std::path::PathBuf>) + 'static,
) {
    #[cfg(windows)]
    then(
        karastella_shell::open_files(owner_or_top(owner), options)
            .ok()
            .flatten()
            .unwrap_or_default(),
    );
    #[cfg(target_os = "android")]
    {
        let _ = owner;
        let multi = options.multi;
        crate::intent::pick_then(move |mut paths| {
            if !multi {
                paths.truncate(1);
            }
            then(paths);
        });
    }
}

/// 選資料夾，選完再接著做（`then` 拿到選的資料夾；取消或不支援是 None）。PC 上當場跳、當場呼叫；
/// Android 要開著「所有檔案存取權」才有真實的路徑，沒有時說明要先開。
#[cfg(any(windows, target_os = "android"))]
pub fn pick_folder_then(
    owner: isize,
    options: &karastella_shell::Common,
    then: impl FnOnce(Option<std::path::PathBuf>) + 'static,
) {
    #[cfg(windows)]
    then(
        karastella_shell::pick_folder(owner_or_top(owner), options)
            .ok()
            .flatten(),
    );
    #[cfg(all(target_os = "android", feature = "app-next"))]
    {
        let _ = owner;
        let title = options.title.clone().unwrap_or_default();
        crate::settings_ui::host::pick_dir(move |p| {
            if p.starts_with("content://") {
                warning_box(
                    &title,
                    &msg_label(
                        "無法直接讀取這個資料夾。請先在桌面歌詞設定的「歌詞探索」頁開啟「直接讀音樂與歌詞（所有檔案存取權）」，再選一次。",
                    ),
                );
                then(None);
            } else {
                then(Some(p.into()));
            }
        });
    }
    #[cfg(all(target_os = "android", not(feature = "app-next")))]
    {
        let _ = (owner, options);
        then(None);
    }
}

/// 輸入法的候選框放在編輯框附近（實體像素的位置與大小）。桌面照 winit 的做法；Android 由系統自己擺，什麼都不做。
pub fn ime_area(win: &slint::Window, x: f32, y: f32, w: f32, h: f32) {
    #[cfg(not(target_os = "android"))]
    {
        use slint::winit_030::WinitWindowAccessor;
        use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};
        win.with_winit_window(|win| {
            win.set_ime_cursor_area(
                PhysicalPosition::new(f64::from(x), f64::from(y)),
                PhysicalSize::new(f64::from(w.max(1.0)), f64::from(h.max(1.0))),
            );
        });
    }
    #[cfg(target_os = "android")]
    let _ = (win, x, y, w, h);
}

#[cfg(test)]
mod tests {
    use super::save_target;
    use std::path::Path;

    #[test]
    fn a_typed_name_becomes_a_file_in_the_folder() {
        let d = Path::new("work");
        let at = |s: &str| save_target(d, s, Some("lrc"));
        assert_eq!(at(" song "), Some(d.join("song.lrc")));
        assert_eq!(at("song.LRC"), Some(d.join("song.LRC")));
        assert_eq!(at("a.b"), Some(d.join("a.b.lrc")));
        for bad in ["", "  ", "..", "a/b", "a:b", "con"] {
            assert_eq!(at(bad), None, "{bad}");
        }
        assert_eq!(save_target(d, "x.tsv", None), Some(d.join("x.tsv")));
    }
}
