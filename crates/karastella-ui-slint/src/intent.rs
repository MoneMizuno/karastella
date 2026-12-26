//! Android：收「用 Karastella 開啟」（`ACTION_VIEW`）與「分享到 Karastella」（`ACTION_SEND`／`SEND_MULTIPLE`）送來的檔
//! （從系統的檔案 App 選），以及第二步：App 裡叫出系統的選檔畫面
//! （長按畫面；結果要 Java 的 `onActivityResult`，在 `android/java/…/KarastellaActivity.java`，打包時另外加進 APK）。
//! App 開著時再分享進來的檔（singleTask 走 `onNewIntent`）也從同一條路交過來。
//!
//! 送來的是 `content://` 的網址，不是路徑：經系統的 ContentResolver 一段一段讀、一段一段寫（不整個放進記憶體），存成 App 自己的資料夾
//! `opened/` 底下的同名檔（寫入經核心的沙箱閘門，工作目錄＝App 的資料夾），之後就和放在資料夾裡的檔一樣處理
//! （音檔＋同名的歌詞一起分享時，歌詞照同名檔找得到）。
//!
//! JNI 用 Slint 的 Android 後端已經在用的 `jni` 0.22.4（同一版，沒有新套件）。

use std::path::{Path, PathBuf};

use jni::objects::{JByteArray, JObject, JString};
use jni::refs::Global;
use jni::{Env, JavaVM, jni_sig, jni_str};

/// 一個送進來的檔最多收多大（比這大的略過並記一行，不留半個檔）。
pub const MAX_BYTES: u64 = 256 << 20;
/// 一次最多收幾個檔。
pub const MAX_FILES: usize = 16;

/// 收到的檔（已經存進 `opened/`）。
#[derive(Debug, Default)]
pub struct Received {
    /// 存好的檔。
    pub saved: Vec<PathBuf>,
    /// 沒收的（名稱或網址＋原因）。
    pub skipped: Vec<String>,
    /// 意圖的動作（記錄用）。
    pub action: String,
}

/// JavaVM 與 Activity 的指標（`init` 會拿走 `AndroidApp`，先記下來給之後的選檔用）。
/// 每次開畫面都換成新的：同一個行程裡 Activity 關掉再打開時（例如按返回鍵結束後再點圖示），
/// 舊的那個已經不在了——只記第一次的話，之後問「畫面看不看得到」都問到舊的（一直說看不到，
/// 播放器以為切到背景而暫停、播放鍵的狀態跟著錯）。
static HANDLES: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

/// 記下 JavaVM 與 Activity（在 `slint::android::init` 之前呼叫；每次開畫面都呼叫）。
pub fn remember(app: &slint::android::AndroidApp) {
    if let Ok(mut h) = HANDLES.lock() {
        *h = Some((app.vm_as_ptr() as usize, app.activity_as_ptr() as usize));
    }
}

/// 現在記著的是哪一個 Activity（只拿來比是不是同一個）。
pub fn mine() -> Option<usize> {
    HANDLES.lock().ok().and_then(|h| h.map(|x| x.1))
}

/// 在 Java 那邊做一件事（接上執行緒、取 Activity；Java 的例外印到系統記錄後清掉，當成錯誤）。
fn with_activity<T>(
    f: impl FnOnce(&mut Env, &JObject) -> Result<T, jni::errors::Error>,
) -> Result<T, jni::errors::Error> {
    let (vm_ptr, activity_ptr) = HANDLES
        .lock()
        .ok()
        .and_then(|h| *h)
        .ok_or(jni::errors::Error::NullPtr("activity"))?;
    // SAFETY: android-activity 文件寫明 vm_as_ptr 是有效的 JavaVM 指標（Slint 的後端用同一個方式取得）
    #[allow(unsafe_code)]
    let vm = JavaVM::singleton().unwrap_or_else(|_| unsafe { JavaVM::from_raw(vm_ptr as *mut _) });
    let activity_ptr = activity_ptr as jni::sys::jobject;
    vm.attach_current_thread(|env| {
        // SAFETY: activity_as_ptr 是 Activity 的全域參考，在 Activity 存在期間有效
        #[allow(unsafe_code)]
        let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&activity_ptr)? };
        let r = f(env, &activity);
        if env.exception_check() {
            env.exception_describe();
            env.exception_clear();
        }
        r
    })
}

/// 問 Java 一件事，問不到時回 `other`。Java 丟了例外就清掉——留著的話，後面每一次呼叫都會失敗。
fn or_else<T>(env: &mut Env, r: Result<T, jni::errors::Error>, other: T) -> T {
    r.unwrap_or_else(|_| {
        if env.exception_check() {
            env.exception_clear();
        }
        other
    })
}

/// 讀 Activity 啟動時的意圖，把送來的檔存進 `<dir>/opened/`。沒有送檔（從桌面圖示開）時回空的。
pub fn receive(app: &slint::android::AndroidApp, dir: &Path) -> Received {
    remember(app);
    let mut out = Received::default();
    match with_activity(|env, activity| {
        let uris = uris_of_intent(env, activity, &mut out)?;
        read_uris(env, activity, uris, &mut out)
    }) {
        Ok(files) => save(dir, files, &mut out),
        Err(e) => out.skipped.push(format!("讀不到送來的檔：{e}")),
    }
    out
}

/// 叫出系統的選檔畫面（長按畫面；可以一次選音檔＋歌詞）。回 false：已經開著，或這個 APK 沒有那段 Java（舊的打包）。
pub fn pick() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("pickFiles"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or(false)
}

/// 系統現在是不是深色（問不到時 `None`）。問 Java 的設定：`AndroidApp::config()` 的那一份，系統切換深淺色之後不會更新。
#[cfg(kt_studio_ui)]
pub(crate) fn system_dark() -> Option<bool> {
    // Configuration.UI_MODE_NIGHT_MASK、UI_MODE_NIGHT_YES
    const NIGHT_MASK: i32 = 0x30;
    const NIGHT_YES: i32 = 0x20;
    with_activity(|env, activity| {
        let res = env
            .call_method(
                activity,
                jni_str!("getResources"),
                jni_sig!("()Landroid/content/res/Resources;"),
                &[],
            )?
            .l()?;
        let config = env
            .call_method(
                &res,
                jni_str!("getConfiguration"),
                jni_sig!("()Landroid/content/res/Configuration;"),
                &[],
            )?
            .l()?;
        env.get_field(&config, jni_str!("uiMode"), jni_sig!("I"))?
            .i()
    })
    .ok()
    .map(|m| m & NIGHT_MASK == NIGHT_YES)
}

thread_local! {
    /// 誰在等選檔的結果（Studio 的開檔、批次…）；沒有人等時選好的檔照舊拿去播
    static WAITING: std::cell::RefCell<Option<PickThen>> = const { std::cell::RefCell::new(None) };
}

type PickThen = Box<dyn FnOnce(Vec<std::path::PathBuf>)>;

/// 選好的一個檔，還沒複製進來（[`pick_one`]）。
#[cfg(kt_studio_ui)]
#[derive(Clone, Debug)]
pub(crate) enum Picked {
    /// 開著所有檔案存取權：真實的路徑
    Path(std::path::PathBuf),
    /// 檔名與網址；內容用 [`copy_in`] 拿
    Uri(String, String),
}

#[cfg(kt_studio_ui)]
type OneThen = Box<dyn FnOnce(Option<Picked>)>;

#[cfg(kt_studio_ui)]
thread_local! {
    /// 誰在等選一個檔（[`pick_one`]）
    static ONE: std::cell::RefCell<Option<OneThen>> = const { std::cell::RefCell::new(None) };
}

/// 叫出選檔畫面（從「下載」開始、只選一個）；選好的不複製，交給 `then` 自己在背景拿——檔案可能很大。
/// 取消、叫不出來時是 None。
#[cfg(kt_studio_ui)]
pub(crate) fn pick_one(then: impl FnOnce(Option<Picked>) + 'static) {
    let ok = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("pickOne"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or(false);
    if ok {
        ONE.with(|w| *w.borrow_mut() = Some(Box::new(then)));
    } else {
        then(None);
    }
}

/// [`copy_in`] 停下來的原因。
#[cfg(kt_studio_ui)]
pub(crate) enum CopyError {
    /// 開頭不是 zip：不必整個複製進來才知道（可能是幾 GB 的影片）
    NotZip,
    /// 打不開
    Unopened,
    Io(karastella_core::sandbox::IoError),
}

/// 把選好的檔（網址；要是 zip）複製到 App 資料夾的 `rel`；`step` 給複製了多少、回 false＝停。背景用。
#[cfg(kt_studio_ui)]
pub(crate) fn copy_in(
    uri: &str,
    dir: &Path,
    rel: &Path,
    max: u64,
    step: impl FnMut(u64) -> bool,
) -> Result<(), CopyError> {
    /// （來源, 讀了多少, 每讀一塊問一次, 開頭不是 zip）
    struct Told<R, F>(R, u64, F, bool);
    impl<R: std::io::Read, F: FnMut(u64) -> bool> std::io::Read for Told<R, F> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !(self.2)(self.1) {
                return Err(std::io::Error::other("canceled"));
            }
            let n = self.0.read(buf)?;
            if self.1 == 0 && !buf[..n].starts_with(b"PK") {
                self.3 = true;
                return Err(std::io::Error::other("not a zip"));
            }
            self.1 += n as u64;
            Ok(n)
        }
    }
    const CHUNK: usize = 1 << 20;
    let sandbox =
        karastella_core::sandbox::Sandbox::open(dir, &Default::default()).map_err(CopyError::Io)?;
    if let Some(d) = rel.parent() {
        sandbox.create_dir_all(d).map_err(CopyError::Io)?;
    }
    let src = DocStream::open(uri, CHUNK).ok_or(CopyError::Unopened)?;
    let src = Told(crate::uri::Capped::new(src, max), 0, step, false);
    let mut src = std::io::BufReader::with_capacity(CHUNK, src);
    match sandbox.write_atomic_from(rel, &mut src) {
        Ok(_) => Ok(()),
        Err(_) if src.get_ref().3 => Err(CopyError::NotZip),
        Err(e) => Err(CopyError::Io(e)),
    }
}

/// 裝置的型號（`android.os.Build.MODEL`）；問不到時 None。
#[cfg(kt_studio_ui)]
pub(crate) fn device_model() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("deviceModel"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 叫出選檔畫面，選好的檔交給 `then`（取消、叫不出來時是空的）。檔案照 [`take`]：有所有檔案存取權時是真實路徑，
/// 否則先複製進 `opened/`。
pub fn pick_then(then: impl FnOnce(Vec<std::path::PathBuf>) + 'static) {
    if pick() {
        WAITING.with(|w| *w.borrow_mut() = Some(Box::new(then)));
    } else {
        then(Vec::new());
    }
}

/// 選檔的結果：有人在等就交給它、回 true。
pub(crate) fn deliver(saved: &[std::path::PathBuf]) -> bool {
    let Some(f) = WAITING.with(|w| w.borrow_mut().take()) else {
        return false;
    };
    f(saved.to_vec());
    true
}

/// 要不要讓 Slint 的文字輸入 View 拿焦點（`KarastellaActivity.setTextInput`）：接了實體鍵盤時，那個 View 拿到焦點，
/// 輸入法就先接走字母鍵的按下（R0 的 S5）；不打字的畫面關掉它。舊的打包（沒有那段 Java）只記一行。
pub fn text_input(on: bool) {
    let r = with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("setTextInput"),
            jni_sig!("(Z)V"),
            &[jni::objects::JValue::from(on)],
        )?;
        Ok(())
    });
    if let Err(e) = r {
        crate::say!("文字輸入 View 的焦點沒設成：{e}");
    }
}

/// 目前播歌大概走哪一種輸出（`KarastellaActivity.outputRoute`；延遲校正照它分開記，暫定 PV-155）。舊的打包回 None。
pub fn output_route() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("outputRoute"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 這台是不是電視（系統回報的介面模式＝UI_MODE_TYPE_TELEVISION；design/player §6.4）。問不到時當成不是。
pub fn is_tv() -> bool {
    with_activity(|env, activity| {
        let name = env.new_string("uimode")?;
        let m = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[jni::objects::JValue::Object(&name)],
            )?
            .l()?;
        if m.is_null() {
            return Ok(false);
        }
        Ok(env
            .call_method(&m, jni_str!("getCurrentModeType"), jni_sig!("()I"), &[])?
            .i()?
            == 4)
    })
    .unwrap_or(false)
}

/// 畫面看不看得到（`KarastellaActivity.uiVisible`；切到背景時暫停，暫定 PV-301）。舊的打包（沒有那段 Java）回 None。
pub fn visible() -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("uiVisible"), jni_sig!("()Z"), &[])?
            .z()
    })
    .ok()
}

/// App 資料夾所在的儲存空間還能用多少位元組（`KarastellaActivity.freeBytes`）；拿不到或舊的打包回 None。
#[cfg(feature = "app-next")]
pub fn free_bytes() -> Option<u64> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("freeBytes"), jni_sig!("()J"), &[])?
            .j()
    })
    .ok()
    .and_then(|n| u64::try_from(n).ok())
}

/// 打開或關掉浮動歌詞（`KarastellaActivity.overlay`）。回 Some(false)：還沒有「顯示在其他應用程式上層」的權限，
/// 已經帶使用者去系統設定；None：舊的打包。
pub fn overlay(on: bool) -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("overlay"),
            jni_sig!("(Z)Z"),
            &[jni::objects::JValue::from(on)],
        )?
        .z()
    })
    .ok()
}

/// App 是不是正顯示自己的歌詞（`KarastellaActivity.overlayHidden`；浮動歌詞照它藏起來或出現，`[overlay] android_in_app`）。
/// 舊的打包（沒有那段 Java）回 None。
pub fn overlay_hidden(hidden: bool) -> Option<()> {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("overlayHidden"),
            jni_sig!("(Z)V"),
            &[jni::objects::JValue::from(hidden)],
        )?
        .v()
    })
    .ok()
}

/// 有沒有「通知存取」（`KarastellaActivity.mediaAccess`）：沒有時帶使用者去系統設定、回 Some(false)。舊的打包回 None。
pub fn media_access() -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("mediaAccess"), jni_sig!("()Z"), &[])?
            .z()
    })
    .ok()
}

/// 有沒有「顯示在其他應用程式上層」（`KarastellaActivity.overlayGranted`；不帶去設定）。舊的打包回 None。
pub fn overlay_granted() -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("overlayGranted"), jni_sig!("()Z"), &[])?
            .z()
    })
    .ok()
}

/// 有沒有「通知存取」（`KarastellaActivity.mediaAccessGranted`；不帶去設定）。舊的打包回 None。
pub fn media_granted() -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("mediaAccessGranted"),
            jni_sig!("()Z"),
            &[],
        )?
        .z()
    })
    .ok()
}

/// 有沒有「所有檔案存取權」（`KarastellaActivity.allFilesAccess`）；沒有且 `ask` 時帶使用者去系統設定。舊的打包回 None。
pub fn all_files_access(ask: bool) -> Option<bool> {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("allFilesAccess"),
            jni_sig!("(Z)Z"),
            &[jni::objects::JValue::from(ask)],
        )?
        .z()
    })
    .ok()
}

/// 叫出系統的選資料夾（歌詞資料夾）；結果用 [`take_lyrics_folder`] 拿。
pub fn pick_lyrics_folder() {
    let r = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("pickLyricsFolder"), jni_sig!("()V"), &[])?;
        Ok(())
    });
    if let Err(e) = r {
        crate::say!("選資料夾叫不出來：{e}");
    }
}

/// 選好的歌詞資料夾網址（取消＝Some("")）；還沒有結果時 None。
pub fn take_lyrics_folder() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("takeLyricsFolder"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 把做好的檔存出去（`KarastellaActivity.saveFile`）：手機、平板叫出系統的「儲存到…」；`downloads`（電視）直接存到
/// 「下載」的 `Karastella` 資料夾。結果用 [`take_saved`] 拿。回 false：叫不出來。
#[cfg(kt_studio_ui)]
pub fn save_file(path: &Path, name: &str, downloads: bool) -> bool {
    let r = with_activity(|env, activity| {
        let p = env.new_string(path.to_string_lossy())?;
        let n = env.new_string(name)?;
        env.call_method(
            activity,
            jni_str!("saveFile"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;Z)V"),
            &[
                jni::objects::JValue::Object(&p),
                jni::objects::JValue::Object(&n),
                jni::objects::JValue::from(downloads),
            ],
        )?
        .v()
    });
    if let Err(e) = &r {
        crate::say!("存檔叫不出來：{e}");
    }
    r.is_ok()
}

/// 存出去的結果。
#[cfg(kt_studio_ui)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedAs {
    /// 存好了；系統用的檔名（同名時會加編號，問不到時是空的）
    Done(String),
    Canceled,
    Failed(String),
}

/// 存好了沒；還沒有結果時 None。
#[cfg(kt_studio_ui)]
pub fn take_saved() -> Option<SavedAs> {
    let s = with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("takeSaved"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()?;
    Some(match s.split_once('\t') {
        Some(("ok", name)) => SavedAs::Done(name.to_string()),
        Some((_, why)) => SavedAs::Failed(why.to_string()),
        None => SavedAs::Canceled,
    })
}

/// 在畫面下方跳一則短訊息（`KarastellaActivity.toast`）。舊的打包沒有這段時什麼都不做。
pub fn toast(text: &str) {
    let r = with_activity(|env, activity| {
        let t = env.new_string(text)?;
        env.call_method(
            activity,
            jni_str!("toast"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[jni::objects::JValue::Object(&t)],
        )?;
        Ok(())
    });
    if let Err(e) = r {
        crate::say!("訊息跳不出來：{e}");
    }
}

/// 短的訊息（`KarastellaActivity.toastShort`，約 2 秒）；舊的打包沒有那段 Java 時改用長的。
pub fn toast_short(text: &str) {
    let r = with_activity(|env, activity| {
        let t = env.new_string(text)?;
        env.call_method(
            activity,
            jni_str!("toastShort"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[jni::objects::JValue::Object(&t)],
        )?;
        Ok(())
    });
    if r.is_err() {
        toast(text);
    }
}

/// 系統剪貼簿放一段文字（`KarastellaActivity.setClipText`）。成功回 true。
pub fn set_clip_text(text: &str) -> bool {
    with_activity(|env, activity| {
        let t = env.new_string(text)?;
        env.call_method(
            activity,
            jni_str!("setClipText"),
            jni_sig!("(Ljava/lang/String;)Z"),
            &[jni::objects::JValue::Object(&t)],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// 系統剪貼簿第一份的文字（`KarastellaActivity.getClipText`）；沒有回 None。
pub fn clip_text() -> Option<String> {
    with_activity(|env, activity| {
        let o = env
            .call_method(
                activity,
                jni_str!("getClipText"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, o)
    })
    .ok()
    .flatten()
}

/// 藏起或放回狀態列（`KarastellaActivity.setStatusBarHidden`；Studio 疊上來時藏，PV-470）。回 false：舊的打包。
pub fn status_bar_hidden(hidden: bool) -> bool {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("setStatusBarHidden"),
            jni_sig!("(Z)V"),
            &[jni::objects::JValue::from(hidden)],
        )?;
        Ok(())
    })
    .is_ok()
}

/// 退到背景（`KarastellaActivity.toBackground`＝`moveTaskToBack`；App 不關、照樣播）。回 false：舊的打包。
pub fn to_background() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("toBackground"), jni_sig!("()V"), &[])?;
        Ok(())
    })
    .is_ok()
}

/// `KarastellaActivity.nativeBack`（Java 的 UI 執行緒）：Slint 沒人接的返回鍵交給事件迴圈處理、回 true（Java 就不照預設
/// 關掉或切走 App）——Studio 或對話框疊在播放器上時關最上面那一層；沒有疊時照播放器的返回鍵（`android::back_unhandled`）。
/// 返回鍵的按鍵事件送給視窗上現在那一層的焦點，焦點不在接返回鍵的地方（疊上來的 Studio、播放器側欄的按鈕）時
/// Android 會照預設關掉或切走 App（window_stack 開頭的說明）。播放器還沒接好時回 false。
extern "system" fn native_back(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jobject,
) -> jni::sys::jboolean {
    if !crate::window_stack::stacked() && !crate::android::player_ready() {
        return false;
    }
    let posted = slint::invoke_from_event_loop(|| {
        if crate::window_stack::stacked() {
            if !crate::window_stack::close_top() {
                crate::say!("返回鍵：疊在上面的已經關了");
            }
        } else {
            crate::android::back_unhandled();
        }
    });
    posted.is_ok()
}

/// 把 [`native_back`] 註冊給 `KarastellaActivity.nativeBack`（每次開畫面都註冊；舊的打包沒有這個方法時回 false）。
pub fn register_back() -> bool {
    with_activity(|env, activity| {
        let class = env.get_object_class(activity)?;
        // SAFETY: native_back 的參數與回傳照 JNI 的 static native boolean nativeBack 寫（JNIEnv*、jclass → jboolean）
        #[allow(unsafe_code)]
        let method = unsafe {
            jni::NativeMethod::from_raw_parts(
                jni_str!("nativeBack"),
                jni_str!("()Z"),
                native_back as *mut std::ffi::c_void,
            )
        };
        // SAFETY: 同上，函式指標和簽章一致、整個行程都在
        #[allow(unsafe_code)]
        unsafe {
            env.register_native_methods(&class, &[method])
        }
    })
    .is_ok()
}

/// 放掉一個資料夾的永久讀取授權（`KarastellaActivity.releaseTree`；從來源拿掉加入的資料夾時，PV-469）。
/// 放掉了（或本來就沒有）回 true；舊的打包或系統拒絕回 false。
pub fn release_tree(tree: &str) -> bool {
    with_activity(|env, activity| {
        let t = env.new_string(tree)?;
        env.call_method(
            activity,
            jni_str!("releaseTree"),
            jni_sig!("(Ljava/lang/String;)Z"),
            &[jni::objects::JValue::Object(&t)],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// 本地時間的 `YYYY-MM-DD HH-MM`（`KarastellaActivity.localStamp`，照系統的時區；PV-467）。舊的打包回 None。
pub fn local_stamp() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("localStamp"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 1970 起的秒數 → 本地時間（`KarastellaActivity.localText`，照系統的時區）：`lang` 給介面語言的地區（例 `zh-TW`）時
/// 用那個語言的短格式（日期＋時間），None＝只有日期的 `YYYY-MM-DD`。
pub fn local_text(secs: i64, lang: Option<&str>) -> Option<String> {
    with_activity(|env, activity| {
        let tag = env.new_string(lang.unwrap_or_default())?;
        let s = env
            .call_method(
                activity,
                jni_str!("localText"),
                jni_sig!("(JLjava/lang/String;Z)Ljava/lang/String;"),
                &[
                    jni::objects::JValue::Long(secs),
                    jni::objects::JValue::Object(&tag),
                    jni::objects::JValue::Bool(lang.is_none()),
                ],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 用系統的檔案 App 打開資料夾（`KarastellaActivity.openFolder`）；開不了回 false。
pub fn open_folder(path: &std::path::Path) -> bool {
    let Some(p) = path.to_str() else { return false };
    with_activity(|env, activity| {
        let t = env.new_string(p)?;
        env.call_method(
            activity,
            jni_str!("openFolder"),
            jni_sig!("(Ljava/lang/String;)Z"),
            &[jni::objects::JValue::Object(&t)],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// 結束 App（`KarastellaActivity.quitApp`：關浮動歌詞、`finishAndRemoveTask`）。回 false：舊的打包。
pub fn quit() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("quitApp"), jni_sig!("()V"), &[])?;
        Ok(())
    })
    .is_ok()
}

/// 主程式結束了：它的 Activity（[`mine`]）還開著就關掉（`KarastellaActivity.loopEnded`；系統自己收掉時不動）。
/// 已經又開了新的 Activity 時什麼都不做：現在記著的是新的那一個。
pub fn loop_ended(mine: Option<usize>) {
    if mine.is_none() || self::mine() != mine {
        return;
    }
    let _ = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("loopEnded"), jni_sig!("()V"), &[])?;
        Ok(())
    });
}

/// 播放中請系統維持最高更新率、暫停時交還（`KarastellaActivity.highRefresh`；PV-429）。回 false：舊的打包或沒有 Activity。
pub fn high_refresh(on: bool) -> bool {
    with_activity(|env, activity| {
        env.call_method(
            activity,
            jni_str!("highRefresh"),
            jni_sig!("(Z)V"),
            &[jni::objects::JValue::Bool(on)],
        )?;
        Ok(())
    })
    .is_ok()
}

/// 系統的高對比開著嗎（`KarastellaActivity.highContrast`）。問不到時當作沒開。
pub fn system_contrast() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("highContrast"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or(false)
}

/// 系統把動畫關掉了沒（無障礙的「移除動畫」或開發人員選項的動畫時長比例設成 0；`KarastellaActivity.animationsOff`）：
/// 讀取中的圖案這時畫靜止的一格（藍圖）。問不到時當作沒關。
pub fn animations_off() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("animationsOff"), jni_sig!("()Z"), &[])?
            .z()
    })
    .unwrap_or(false)
}

/// 播放狀態交給通知區與鎖定畫面的播放控制（`KarastellaActivity.mediaUpdate`；JSON，見 `player_ui::media_json`）。
/// 回 false：舊的打包或沒有 Activity。
pub fn media_update(json: &str) -> bool {
    with_activity(|env, activity| {
        let t = env.new_string(json)?;
        env.call_method(
            activity,
            jni_str!("mediaUpdate"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[jni::objects::JValue::Object(&t)],
        )?;
        Ok(())
    })
    .is_ok()
}

/// 這首的封面交給通知區與鎖定畫面（`KarastellaActivity.mediaArt`；原始的圖檔資料，空的＝沒有封面、用 App 圖示）。
/// Java 端在背景解碼、縮到 512 px 以內。回 false：舊的打包或沒有 Activity。
pub fn media_art(data: &[u8]) -> bool {
    with_activity(|env, activity| {
        let arr = env.byte_array_from_slice(data)?;
        env.call_method(
            activity,
            jni_str!("mediaArt"),
            jni_sig!("([B)V"),
            &[jni::objects::JValue::Object(&arr)],
        )?;
        Ok(())
    })
    .is_ok()
}

/// 通知區、耳機按鍵的指令與音訊焦點、裝置變化的事件（`KarastellaActivity.takeMediaEvent`；一次一筆，沒有時 None）。
pub fn take_media_event() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("takeMediaEvent"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 叫出系統的選資料夾，從內部儲存的 `initial` 開始（`KarastellaActivity.pickFolder`；結果用 [`take_lyrics_folder`] 拿）。
pub fn pick_folder(initial: &str) {
    let r = with_activity(|env, activity| {
        let s = env.new_string(initial)?;
        env.call_method(
            activity,
            jni_str!("pickFolder"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[jni::objects::JValue::Object(&s)],
        )?
        .v()
    });
    if let Err(e) = r {
        crate::say!("選資料夾：叫不出系統的畫面（{e}）");
    }
}

/// 走訪授權過的資料夾（`KarastellaActivity.listTree`）：每個檔一行「相對路徑\t大小\t網址」。讀不了（授權沒了）時 None。
/// 可以在背景執行緒叫。
pub fn list_tree(tree: &str) -> Option<String> {
    with_activity(|env, activity| {
        let t = env.new_string(tree)?;
        let s = env
            .call_method(
                activity,
                jni_str!("listTree"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                &[jni::objects::JValue::Object(&t)],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 讀授權過的一個文件，最多 `max` 位元組（`KarastellaActivity.readDocument`）。讀不了或太大時 None。
pub fn read_document(uri: &str, max: usize) -> Option<Vec<u8>> {
    with_activity(|env, activity| {
        let u = env.new_string(uri)?;
        let arr = env
            .call_method(
                activity,
                jni_str!("readDocument"),
                jni_sig!("(Ljava/lang/String;I)[B"),
                &[
                    jni::objects::JValue::Object(&u),
                    jni::objects::JValue::Int(i32::try_from(max).unwrap_or(i32::MAX)),
                ],
            )?
            .l()?;
        if arr.is_null() {
            return Ok(None);
        }
        let arr = env.cast_local::<JByteArray>(arr)?;
        let n = arr.len(env)?;
        let mut buf = vec![0i8; n];
        arr.get_region(env, 0, &mut buf)?;
        Ok(Some(buf.into_iter().map(|b| b as u8).collect::<Vec<u8>>()))
    })
    .ok()
    .flatten()
}

/// 授權過的文件的讀取串流（`KarastellaActivity.openStream`／`readStream`／`closeStream`）：一段一段經 JNI 讀，
/// 不必把整個檔放進記憶體，也不必另外開檔（給沙箱的 `write_atomic_from`）。丟掉時關串流。
pub struct DocStream {
    handle: i32,
    /// Java 那邊的緩衝與這邊的複本：一路重用（來源常常一次只給幾 KB，每次都配一塊大的會很慢）
    java: Global<JByteArray<'static>>,
    here: Vec<i8>,
    /// 讀過失敗（給呼叫端分「讀不了」與「寫不了」）
    failed: std::cell::Cell<bool>,
}

impl DocStream {
    /// 打開；`chunk`：一次最多讀多少。打不開時 None。
    pub fn open(uri: &str, chunk: usize) -> Option<DocStream> {
        let chunk = chunk.clamp(1, 1 << 24);
        let (handle, java) = with_activity(|env, activity| {
            let buf = env.new_byte_array(chunk)?;
            let buf = env.new_global_ref(&buf)?;
            let u = env.new_string(uri)?;
            let handle = env
                .call_method(
                    activity,
                    jni_str!("openStream"),
                    jni_sig!("(Ljava/lang/String;)I"),
                    &[jni::objects::JValue::Object(&u)],
                )?
                .i()?;
            Ok((handle, buf))
        })
        .ok()?;
        (handle > 0).then(|| DocStream {
            handle,
            java,
            here: vec![0; chunk],
            failed: std::cell::Cell::new(false),
        })
    }

    /// 讀過失敗嗎。
    pub fn failed(&self) -> bool {
        self.failed.get()
    }
}

impl std::io::Read for DocStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let want = self.here.len().min(buf.len());
        if want == 0 {
            return Ok(0);
        }
        let (handle, java, here) = (self.handle, &self.java, &mut self.here);
        let n = with_activity(|env, activity| {
            let n = env
                .call_method(
                    activity,
                    jni_str!("readStream"),
                    jni_sig!("(I[BI)I"),
                    &[
                        jni::objects::JValue::Int(handle),
                        jni::objects::JValue::Object(java),
                        jni::objects::JValue::Int(want as i32),
                    ],
                )?
                .i()?;
            // 讀不了是負的；讀完是 0
            let Ok(n) = usize::try_from(n) else {
                return Ok(None);
            };
            let n = n.min(want);
            java.get_region(env, 0, &mut here[..n])?;
            Ok(Some(n))
        })
        .map_err(|e| {
            self.failed.set(true);
            std::io::Error::other(e.to_string())
        })?
        .ok_or_else(|| {
            self.failed.set(true);
            std::io::Error::other("讀不了")
        })?;
        for (d, s) in buf.iter_mut().zip(&self.here[..n]) {
            *d = *s as u8;
        }
        Ok(n)
    }
}

impl Drop for DocStream {
    fn drop(&mut self) {
        let h = self.handle;
        let r = with_activity(|env, activity| {
            env.call_method(
                activity,
                jni_str!("closeStream"),
                jni_sig!("(I)V"),
                &[jni::objects::JValue::Int(h)],
            )?
            .v()
        });
        if let Err(e) = r {
            crate::say!("關不掉串流 {h}（{e}）");
        }
    }
}

/// 系統掛上的儲存位置（`KarastellaActivity.storageVolumes`；JSON，見 `player_ui::parse_volumes`）。舊的打包或查不了時 None。
pub fn storage_volumes() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("storageVolumes"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 「音樂與音訊」權限（`KarastellaActivity.audioPermission`；android-flows §4.2）：0＝有、1＝可以向系統要、2＝系統不再問。
/// 舊的打包回 None。
pub fn audio_permission() -> Option<i32> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("audioPermission"), jni_sig!("()I"), &[])?
            .i()
    })
    .ok()
}

/// App 自己的資料夾（[`watch_folders`] 記的）：看得到什麼和權限無關。
static APP_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// App 現在看得到什麼：什麼時候問的、權限的狀態（沒有「所有檔案存取權」時加上媒體庫的版本）、記憶卡拔插過幾次。
type View = (std::time::Instant, Option<u64>, Option<i32>);
static VIEW: std::sync::Mutex<Option<View>> = std::sync::Mutex::new(None);

/// 問一次用多久：走訪幾百個資料夾時不必每一個都問系統。
const VIEW_FOR: std::time::Duration = std::time::Duration::from_millis(200);

/// 記得的資料夾內容，核對時連「App 看得到什麼」一起比（folder-scan §3）。
///
/// 沒有權限時系統把檔案藏起來，給了權限之後資料夾的變更時刻不會變；只有「音樂與音訊」權限時，
/// 剛複製進來的檔要等系統掃描過才看得到，那時資料夾的變更時刻也早就過了。
///
/// 記憶卡、隨身碟只在這次開 App、又沒有拔插過的時候沿用（[`card_stamp`]）。
pub fn watch_folders(app_dir: &Path) {
    let _ = APP_DIR.set(app_dir.to_path_buf());
    karastella_core::scan::set_stamp_of(|dir| {
        let mut s = karastella_core::scan::native_stamp(dir).or_else(|| card_stamp(dir))?;
        if !APP_DIR.get().is_some_and(|a| dir.starts_with(a)) {
            // 問不到（浮動歌詞的行程沒有 Activity）：不沿用
            s.id ^= view()?.1?;
        }
        Some(s)
    });
}

/// 記憶卡、隨身碟（`/storage/<編號>/…`）的憑據。在裝置上核對過：新增與改名時兩個時刻都更新，刪除時只有「修改」的時刻更新，
/// 所以兩個都看；拿到別台裝置改過的卡時刻不一定會變，所以加上「哪一次開 App」與拔插過幾次。
fn card_stamp(dir: &Path) -> Option<karastella_core::scan::Stamp> {
    use std::hash::{Hash, Hasher};
    use std::os::unix::fs::MetadataExt;
    static LAUNCH: std::sync::LazyLock<(u32, std::time::SystemTime)> =
        std::sync::LazyLock::new(|| (std::process::id(), std::time::SystemTime::now()));
    let volume = dir.strip_prefix("/storage").ok()?.components().next()?;
    if ["emulated", "self"]
        .iter()
        .any(|x| volume.as_os_str() == *x)
    {
        return None;
    }
    let plugged = view()?.2?;
    let m = std::fs::metadata(dir).ok()?;
    let ns = |s: i64, n: i64| s.checked_mul(1_000_000_000)?.checked_add(n);
    let (changed, modified) = (
        ns(m.ctime(), m.ctime_nsec())?,
        ns(m.mtime(), m.mtime_nsec())?,
    );
    let mut h = std::hash::DefaultHasher::new();
    // 不看檔案編號：exFAT 沒有固定的編號，系統每次重新載入那個資料夾都會換一個
    (modified, *LAUNCH, plugged).hash(&mut h);
    Some(karastella_core::scan::Stamp {
        changed_ns: changed.max(modified),
        id: h.finish(),
    })
}

/// 這次開 App 以來，記憶卡、隨身碟拔插過幾次（`KarastellaActivity.volumeChanges`）；問不到時 None。
fn volume_changes() -> Option<i32> {
    with_activity(|env, activity| {
        env.call_method(activity, jni_str!("volumeChanges"), jni_sig!("()I"), &[])?
            .i()
    })
    .ok()
    .filter(|n| *n >= 0)
}

/// 權限剛變：下一次核對重新問。
pub fn view_changed() {
    if let Ok(mut g) = VIEW.lock() {
        *g = None;
    }
}

fn view() -> Option<View> {
    use std::hash::{Hash, Hasher};
    let mut g = VIEW.lock().ok()?;
    if let Some(v) = *g
        && v.0.elapsed() < VIEW_FOR
    {
        return Some(v);
    }
    let key = (|| {
        let all = all_files_access(false)?;
        let audio = audio_permission()? == 0;
        let library = if all { None } else { Some(library_version()?) };
        // 固定的算法（不是每次啟動都不同的雜湊）：記在檔案裡，下次開 App 還要比
        let mut h = std::hash::DefaultHasher::new();
        (all, audio, library).hash(&mut h);
        Some(h.finish())
    })();
    let v = (std::time::Instant::now(), key, volume_changes());
    *g = Some(v);
    Some(v)
}

/// 向系統要「音樂與音訊」權限（`KarastellaActivity.requestAudio`；跳系統的權限框）。
pub fn request_audio() {
    let r = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("requestAudio"), jni_sig!("()V"), &[])?
            .v()
    });
    if let Err(e) = r {
        crate::say!("要權限：叫不出系統的權限框（{e}）");
    }
}

/// 打開這個 App 的「應用程式資訊」頁（`KarastellaActivity.openAppInfo`；系統不再問權限時）。
pub fn open_app_info() {
    let r = with_activity(|env, activity| {
        env.call_method(activity, jni_str!("openAppInfo"), jni_sig!("()V"), &[])?
            .v()
    });
    if let Err(e) = r {
        crate::say!("要權限：打不開 App 資訊頁（{e}）");
    }
}

/// Android 媒體庫的音樂（`KarastellaActivity.queryLibrary`；JSON，見 `library::parse_tracks`）。沒有權限或查不了時 None（不跳權限框；先出授權說明卡）。
pub fn query_library() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("queryLibrary"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 別的 App 正在播的（`KarastellaActivity.nowPlaying`；JSON，見 `other_song::parse`）。沒有「通知存取」或沒有在播時 None。
#[cfg(kt_studio)]
pub fn now_playing() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("nowPlaying"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 媒體庫現在的版本（`KarastellaActivity.libraryVersion`；一有變動就不同）；問不到時 None。
pub fn library_version() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("libraryVersion"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 系統的三個顏色（`KarastellaActivity.systemColors`："#視窗底色,#文字,#強調色"）；沒有 Activity 時 None。
pub fn system_colors() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("systemColors"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 浮動歌詞通知列「改選歌詞」交來的這首（JSON：path、subsong、artist、title）；沒有時 None（取一次就清掉）。
pub fn take_choose() -> Option<String> {
    with_activity(|env, activity| {
        let s = env
            .call_method(
                activity,
                jni_str!("takeChoose"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        java_string(env, s)
    })
    .ok()
    .flatten()
}

/// 歌詞資料夾同步的結果。
#[derive(Debug, Default)]
pub struct Synced {
    /// 複製了幾個（新的或大小變了）
    pub copied: usize,
    /// 已經一樣、沒有複製
    pub same: usize,
    /// 不是歌詞檔、太大、讀不了或存不了
    pub skipped: usize,
}

/// 同步時一個檔最多幾位元組（歌詞是小的文字檔）。
const SYNC_MAX_BYTES: usize = 4 << 20;

/// 把授權過的歌詞資料夾（`tree`，content:// 網址）裡的歌詞檔複製到 `dir/lyrics/`（保留子資料夾；暫定，PV-307）：
/// 只複製歌詞格式（核心的 `ext_rank` 認得的：lrc、kra、ass、ssa、vtt、srt、txt）、4 MB 以內；本機沒有或大小不同才讀、才寫
/// （寫檔經核心的沙箱閘門）。只加不刪：來源刪掉的檔留著。授權沒了回 Err。可以在背景執行緒叫。
pub fn sync_lyrics(tree: &str, dir: &Path) -> Result<Synced, String> {
    let listing = with_activity(|env, activity| {
        let t = env.new_string(tree)?;
        let s = env
            .call_method(
                activity,
                jni_str!("listTree"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                &[jni::objects::JValue::Object(&t)],
            )?
            .l()?;
        java_string(env, s)
    })
    .map_err(|e| e.to_string())?
    .ok_or("無法讀取歌詞資料夾（存取權限可能已失效，請重新選取）。")?;
    let sandbox = karastella_core::sandbox::Sandbox::open(dir, &Default::default())
        .map_err(|e| format!("App 的資料夾打不開：{}", e.code))?;
    // 每個歌詞資料夾各自一個子資料夾（一個到多個，PV-321）
    let dest = dir
        .join("lyrics")
        .join(crate::tablet_settings::tree_slot(tree));
    let mut out = Synced::default();
    for line in listing.lines() {
        let mut f = line.splitn(3, '\t');
        let (Some(rel), Some(size), Some(uri)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let size: i64 = size.parse().unwrap_or(-1);
        let ext = rel.rsplit_once('.').map_or("", |(_, e)| e);
        // 相對路徑只接受一般的名字（不跟 ..、不帶根目錄）
        let safe = rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'));
        if !safe
            || karastella_core::discovery::ext_rank(ext, &[]).is_none()
            || size > SYNC_MAX_BYTES as i64
        {
            out.skipped += 1;
            continue;
        }
        let target = dest.join(rel);
        if size >= 0 && std::fs::metadata(&target).is_ok_and(|m| m.len() == size as u64) {
            out.same += 1;
            continue;
        }
        let bytes = with_activity(|env, activity| {
            let u = env.new_string(uri)?;
            let arr = env
                .call_method(
                    activity,
                    jni_str!("readDocument"),
                    jni_sig!("(Ljava/lang/String;I)[B"),
                    &[
                        jni::objects::JValue::Object(&u),
                        jni::objects::JValue::Int(SYNC_MAX_BYTES as i32),
                    ],
                )?
                .l()?;
            if arr.is_null() {
                return Ok(None);
            }
            let arr = env.cast_local::<JByteArray>(arr)?;
            let n = arr.len(env)?;
            let mut buf = vec![0i8; n];
            arr.get_region(env, 0, &mut buf)?;
            Ok(Some(buf.into_iter().map(|b| b as u8).collect::<Vec<u8>>()))
        })
        .ok()
        .flatten();
        let Some(bytes) = bytes else {
            out.skipped += 1;
            continue;
        };
        let written = target
            .parent()
            .map_or(Ok(()), |p| sandbox.create_dir_all(p))
            .and_then(|()| sandbox.write_atomic(&target, &bytes).map(|_| ()));
        match written {
            Ok(()) => out.copied += 1,
            Err(_) => out.skipped += 1,
        }
    }
    crate::lyric_index::forget();
    Ok(out)
}

/// 把文字（打好的歌詞）交給系統的分享選單（`KarastellaActivity.shareText`；暫定 PV-151）。
pub fn share_text(title: &str, text: &str) -> Result<(), String> {
    with_activity(|env, activity| {
        let t = env.new_string(title)?;
        let x = env.new_string(text)?;
        env.call_method(
            activity,
            jni_str!("shareText"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
            &[
                jni::objects::JValue::Object(&t),
                jni::objects::JValue::Object(&x),
            ],
        )?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// 把幾個檔（記錄檔）交給系統的分享畫面（`KarastellaActivity.shareFiles`）。回有沒有檔可以分享。
pub fn share_files(title: &str, files: &[std::path::PathBuf]) -> Result<bool, String> {
    let list: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
    with_activity(|env, activity| {
        let t = env.new_string(title)?;
        let x = env.new_string(list.join("\n"))?;
        env.call_method(
            activity,
            jni_str!("shareFiles"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Z"),
            &[
                jni::objects::JValue::Object(&t),
                jni::objects::JValue::Object(&x),
            ],
        )?
        .z()
    })
    .map_err(|e| e.to_string())
}

/// 選檔畫面選好的（或 App 開著時分享進來的）檔：讀進來存進 `<dir>/opened/`。還沒有新的回 None（取消＝空的）。
pub fn take(dir: &Path) -> Option<Received> {
    let mut out = Received {
        action: "pick".into(),
        ..Received::default()
    };
    let got = with_activity(|env, activity| {
        let arr = env
            .call_method(
                activity,
                jni_str!("takeFiles"),
                jni_sig!("()[Landroid/net/Uri;"),
                &[],
            )?
            .l()?;
        if arr.is_null() {
            return Ok(None);
        }
        let arr = env.cast_local::<jni::objects::JObjectArray>(arr)?;
        let n = arr.len(env)?;
        // 「所有檔案存取權」開著時：內部儲存空間的檔直接用真實路徑（不複製；同名歌詞照音檔旁邊找，PV-317）
        let direct = all_files_on(dir) && {
            let r = env
                .call_method(
                    activity,
                    jni_str!("allFilesAccess"),
                    jni_sig!("(Z)Z"),
                    &[jni::objects::JValue::from(false)],
                )
                .and_then(|v| v.z());
            or_else(env, r, false)
        };
        let mut uris = Vec::with_capacity(n);
        for i in 0..n {
            let u = arr.get_element(env, i)?;
            if u.is_null() {
                continue;
            }
            if direct {
                // 讀不出網址的這一個照一般的走（那裡會說是第幾個），不連累其他的
                let r = uri_text(env, &u);
                let text = or_else(env, r, String::new());
                if let Some(p) = real_path(&text)
                    && p.is_file()
                {
                    out.saved.push(p);
                    continue;
                }
            }
            uris.push(u);
        }
        read_uris(env, activity, uris, &mut out).map(Some)
    });
    #[cfg(kt_studio_ui)]
    if !matches!(got, Ok(None))
        && let Some(f) = ONE.with(|w| w.borrow_mut().take())
    {
        let path = out.saved.drain(..).next().map(Picked::Path);
        let uri = got.ok().flatten().and_then(|f| f.into_iter().next());
        // 等這一輪的回呼做完再開對話框
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            f(path.or(uri.map(|(name, uri)| Picked::Uri(name, uri))));
        });
        return Some(out);
    }
    match got {
        Ok(None) => return None,
        Ok(Some(files)) => save(dir, files, &mut out),
        Err(e) => out.skipped.push(format!("讀不到選好的檔：{e}")),
    }
    Some(out)
}

/// 設定的「直接讀音樂與歌詞」（`[overlay] android_all_files`）開著沒有。
pub(crate) fn all_files_on(dir: &Path) -> bool {
    karastella_core::sandbox::ConfigDir::open(dir, false)
        .map(|cd| karastella_core::settings::store::load(&cd).layer)
        .ok()
        .and_then(|l| crate::tablet_settings::lookup(&l, crate::tablet_settings::ALL_FILES))
        .is_some_and(|v| matches!(v, karastella_core::settings::Value::Bool(true)))
}

/// 系統選檔畫面給的內部儲存空間網址 → 真實路徑
/// （`content://com.android.externalstorage.documents/document/primary%3AMusic%2F…` → `/storage/emulated/0/Music/…`）。
/// 別的提供者（媒體庫、雲端）回 None，照舊複製。
pub(crate) fn real_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.strip_prefix("content://com.android.externalstorage.documents/document/")?;
    let id = String::from_utf8(crate::uri::percent_decode(rest)).ok()?;
    let rel = id.strip_prefix("primary:")?;
    // 只接受一般的相對路徑：不跟 `..`，也不收空的路徑段（開頭是斜線時 join 會丟掉前面的部分）
    if rel.split('/').any(|c| matches!(c, "" | "." | "..")) {
        return None;
    }
    Some(std::path::Path::new("/storage/emulated/0").join(rel))
}

/// 送來的檔（檔名, 網址）一個一個存進 `<dir>/opened/`：邊讀邊寫，寫入經核心的沙箱閘門；讀到一半失敗、超過上限時
/// 不留半個檔，原本有同名的也不動。
fn save(dir: &Path, files: Vec<(String, String)>, out: &mut Received) {
    if files.is_empty() {
        return;
    }
    let sandbox = match karastella_core::sandbox::Sandbox::open(dir, &Default::default()) {
        Ok(s) => s,
        Err(e) => {
            out.skipped.push(format!("App 的資料夾打不開：{}", e.code));
            return;
        }
    };
    let opened = dir.join("opened");
    if let Err(e) = sandbox.create_dir_all(&opened) {
        out.skipped.push(format!("opened/ 建不了：{}", e.code));
        return;
    }
    // 檔名相同、來源不同的各放各的（opened.rs）
    let record = opened.join(OPENED_RECORD);
    let record = sandbox.read(&record, 1 << 20).unwrap_or_default();
    let record = crate::opened::read(&String::from_utf8_lossy(&record));
    let there = |k: usize| -> Vec<String> {
        let dir = if k == 1 {
            opened.clone()
        } else {
            opened.join(k.to_string())
        };
        let list = std::fs::read_dir(dir).into_iter().flatten().flatten();
        list.map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let places = crate::opened::places(&files, &record, there);
    let mut added = Vec::new();
    for ((name, uri), at) in files.into_iter().zip(places) {
        // 一次經 JNI 讀這麼多
        const CHUNK: usize = 1 << 20;
        let Some(src) = DocStream::open(&uri, CHUNK) else {
            out.skipped.push(format!("{name}：讀不到（打不開）"));
            continue;
        };
        // io::copy 每次只給 8 KiB 的緩衝：包一層大的，一次讀滿
        let mut src =
            std::io::BufReader::with_capacity(CHUNK, crate::uri::Capped::new(src, MAX_BYTES));
        let path = opened.join(&at);
        if let Some(dir) = path.parent().filter(|d| *d != opened)
            && let Err(e) = sandbox.create_dir_all(dir)
        {
            out.skipped.push(format!("{name}：存不了（{}）", e.code));
            continue;
        }
        match sandbox.write_atomic_from(&path, &mut src) {
            Ok(_) => {
                out.saved.push(path);
                added.push((at, uri));
            }
            Err(e) => {
                let src = src.get_ref();
                out.skipped.push(if src.over() {
                    format!("{name}：超過 {} MiB", MAX_BYTES >> 20)
                } else if src.inner().failed() {
                    format!("{name}：讀不到（讀到一半失敗）")
                } else {
                    format!("{name}：存不了（{}）", e.code)
                });
            }
        }
    }
    note_and_prune(&sandbox, &opened, record, &added);
}

/// opened/ 只留最近幾次選的（PV-319）。
const OPENED_KEEP: usize = 5;
/// App 自己複製進 opened/ 的紀錄（[`crate::opened::Line`]）。只刪記在這裡的檔：別人放進來的不碰。
const OPENED_RECORD: &str = ".kotonoha-copied";

/// 記下這次複製進來的檔，照紀錄刪掉比最近 `OPENED_KEEP` 次更舊的（經沙箱的具名刪除 `RemoveOp::OpenedFile`）。
fn note_and_prune(
    sandbox: &karastella_core::sandbox::Sandbox,
    opened: &Path,
    record: Vec<crate::opened::Line>,
    added: &[(String, String)],
) {
    if added.is_empty() {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let (mut kept, drop) = crate::opened::plan(record, added, now, OPENED_KEEP);
    for name in drop {
        match sandbox.remove(&karastella_core::sandbox::RemoveOp::OpenedFile(
            name.clone().into(),
        )) {
            Ok(()) => crate::say!("opened/：刪掉舊的 {name}"),
            // 已經不在：紀錄拿掉就好
            Err(e) if e.code == "io.not_found" => {}
            // 刪不掉：留在紀錄裡，下次再試
            Err(e) => {
                crate::say!("opened/：{name} 刪不掉（{}）", e.code);
                kept.push(crate::opened::Line {
                    round: 0,
                    at: name,
                    from: String::new(),
                });
            }
        }
    }
    let text = crate::opened::write(&kept);
    if let Err(e) = sandbox.write_atomic(&opened.join(OPENED_RECORD), text.as_bytes()) {
        crate::say!("opened/ 的紀錄寫不了：{}", e.code);
    }
}

/// 啟動時的意圖裡的網址。
fn uris_of_intent<'l>(
    env: &mut Env<'l>,
    activity: &JObject,
    out: &mut Received,
) -> Result<Vec<JObject<'l>>, jni::errors::Error> {
    let intent = env
        .call_method(
            activity,
            jni_str!("getIntent"),
            jni_sig!("()Landroid/content/Intent;"),
            &[],
        )?
        .l()?;
    if intent.is_null() {
        return Ok(Vec::new());
    }
    let action = env
        .call_method(
            &intent,
            jni_str!("getAction"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    out.action = java_string(env, action)?.unwrap_or_default();
    // 網址：SEND／SEND_MULTIPLE 放在 ClipData（系統會補上），VIEW 是 getData
    let mut uris: Vec<JObject> = Vec::new();
    let clip = env
        .call_method(
            &intent,
            jni_str!("getClipData"),
            jni_sig!("()Landroid/content/ClipData;"),
            &[],
        )?
        .l()?;
    if !clip.is_null() {
        let n = env
            .call_method(&clip, jni_str!("getItemCount"), jni_sig!("()I"), &[])?
            .i()?;
        for i in 0..n.max(0) {
            let item = env
                .call_method(
                    &clip,
                    jni_str!("getItemAt"),
                    jni_sig!("(I)Landroid/content/ClipData$Item;"),
                    &[jni::objects::JValue::Int(i)],
                )?
                .l()?;
            if item.is_null() {
                continue;
            }
            let uri = env
                .call_method(
                    &item,
                    jni_str!("getUri"),
                    jni_sig!("()Landroid/net/Uri;"),
                    &[],
                )?
                .l()?;
            if !uri.is_null() {
                uris.push(uri);
            }
        }
    }
    // 有的 App 只放在 EXTRA_STREAM（系統沒有幫忙搬進 ClipData 時，例：adb 的 am）
    if uris.is_empty() {
        let key = env.new_string("android.intent.extra.STREAM")?;
        if out.action == "android.intent.action.SEND_MULTIPLE" {
            let list = env
                .call_method(
                    &intent,
                    jni_str!("getParcelableArrayListExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/util/ArrayList;"),
                    &[jni::objects::JValue::Object(&key)],
                )?
                .l()?;
            if !list.is_null() {
                let n = env
                    .call_method(&list, jni_str!("size"), jni_sig!("()I"), &[])?
                    .i()?;
                for i in 0..n.max(0) {
                    let uri = env
                        .call_method(
                            &list,
                            jni_str!("get"),
                            jni_sig!("(I)Ljava/lang/Object;"),
                            &[jni::objects::JValue::Int(i)],
                        )?
                        .l()?;
                    if !uri.is_null() {
                        uris.push(uri);
                    }
                }
            }
        } else if out.action == "android.intent.action.SEND" {
            let uri = env
                .call_method(
                    &intent,
                    jni_str!("getParcelableExtra"),
                    jni_sig!("(Ljava/lang/String;)Landroid/os/Parcelable;"),
                    &[jni::objects::JValue::Object(&key)],
                )?
                .l()?;
            if !uri.is_null() {
                uris.push(uri);
            }
        }
    }
    if uris.is_empty() {
        let uri = env
            .call_method(
                &intent,
                jni_str!("getData"),
                jni_sig!("()Landroid/net/Uri;"),
                &[],
            )?
            .l()?;
        if !uri.is_null() {
            uris.push(uri);
        }
    }
    Ok(uris)
}

/// 一串網址要收哪些、叫什麼名稱：(檔名, 網址)。內容由 [`save`] 一個一個讀。
fn read_uris(
    env: &mut Env,
    activity: &JObject,
    uris: Vec<JObject>,
    out: &mut Received,
) -> Result<Vec<(String, String)>, jni::errors::Error> {
    if uris.is_empty() {
        return Ok(Vec::new());
    }
    let resolver = env
        .call_method(
            activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )?
        .l()?;
    let mut files = Vec::new();
    for (k, uri) in uris.into_iter().enumerate() {
        if k >= MAX_FILES {
            out.skipped
                .push(format!("超過 {MAX_FILES} 個檔，後面的略過"));
            break;
        }
        let r = uri_text(env, &uri);
        let shown = or_else(env, r, String::new());
        if shown.is_empty() {
            out.skipped.push(format!("第 {} 個檔：網址讀不出來", k + 1));
            continue;
        }
        if !crate::uri::may_read(&shown) {
            let name = crate::demo::safe_name(&crate::demo::fallback_name(&shown, k), k);
            out.skipped.push(format!("{name}：不收這種網址的檔"));
            continue;
        }
        let r = display_name(env, &resolver, &uri);
        let name = or_else(env, r, None).unwrap_or_else(|| crate::demo::fallback_name(&shown, k));
        let name = crate::demo::safe_name(&name, k);
        files.push((name, shown));
    }
    Ok(files)
}

/// Java 字串 → Rust（null → None）。
fn java_string(env: &mut Env, obj: JObject) -> Result<Option<String>, jni::errors::Error> {
    if obj.is_null() {
        return Ok(None);
    }
    let s = env.cast_local::<JString>(obj)?;
    let chars = s.mutf8_chars(env)?;
    Ok(Some(chars.to_string()))
}

/// 網址的文字（記錄與備用檔名）。
fn uri_text(env: &mut Env, uri: &JObject) -> Result<String, jni::errors::Error> {
    let s = env
        .call_method(
            uri,
            jni_str!("toString"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    Ok(java_string(env, s)?.unwrap_or_default())
}

/// 檔名：問 ContentResolver 的 `_display_name`（OpenableColumns.DISPLAY_NAME）。
fn display_name(
    env: &mut Env,
    resolver: &JObject,
    uri: &JObject,
) -> Result<Option<String>, jni::errors::Error> {
    let null = JObject::null();
    let cursor = env
        .call_method(
            resolver,
            jni_str!("query"),
            jni_sig!(
                "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"
            ),
            &[
                jni::objects::JValue::Object(uri),
                jni::objects::JValue::Object(&null),
                jni::objects::JValue::Object(&null),
                jni::objects::JValue::Object(&null),
                jni::objects::JValue::Object(&null),
            ],
        )?
        .l()?;
    if cursor.is_null() {
        return Ok(None);
    }
    let col = env.new_string("_display_name")?;
    let idx = env
        .call_method(
            &cursor,
            jni_str!("getColumnIndex"),
            jni_sig!("(Ljava/lang/String;)I"),
            &[jni::objects::JValue::Object(&col)],
        )?
        .i()?;
    let first = env
        .call_method(&cursor, jni_str!("moveToFirst"), jni_sig!("()Z"), &[])?
        .z()?;
    let name = if idx >= 0 && first {
        let s = env
            .call_method(
                &cursor,
                jni_str!("getString"),
                jni_sig!("(I)Ljava/lang/String;"),
                &[jni::objects::JValue::Int(idx)],
            )?
            .l()?;
        java_string(env, s)?
    } else {
        None
    };
    env.call_method(&cursor, jni_str!("close"), jni_sig!("()V"), &[])?;
    Ok(name)
}
