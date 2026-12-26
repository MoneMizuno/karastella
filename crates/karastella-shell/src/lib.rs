//! 平台薄層：作業系統的檔案對話框（design/dialogs §1.1）。
//!
//! Qt 的 `QFileDialog` 關閉時會把最近的資料夾寫進 Qt 的共用設定（Windows 是登錄檔），
//! 那在工作目錄以外、和機器上所有 Qt 程式共用，所以 Studio 與桌面歌詞改用這裡。
//!
//! - 只在擁有 `owner` 視窗的執行緒（GUI 的主執行緒）呼叫；對話框強制回應、掛在 `owner` 上。
//! - 不持有核心的任何鎖：對話框開著時 Qt 的計時器照常跑，由畫面端自己決定要不要動作。
//! - 同時只能開一個；第二個呼叫回 [`ShellError::Busy`]。
//! - 作業系統的對話框自己會記最近的位置（照 `client_guid` 分開記）；這是作業系統的行為，在隱私說明揭露。

use std::path::PathBuf;

#[cfg(windows)]
pub mod alert;
#[cfg(windows)]
pub mod bridge;
// player-bridge 的伺服器（Linux／Android：Unix 抽象命名空間 socket；plugin-ipc §2；Android 的浮動歌詞也用它）。介面和 Windows 版相同
#[cfg(any(target_os = "linux", target_os = "android"))]
#[path = "bridge_unix.rs"]
pub mod bridge;
pub mod bridge_client;
#[cfg(windows)]
pub mod event;
#[cfg(target_os = "linux")]
#[path = "event_unix.rs"]
pub mod event;
#[cfg(windows)]
pub mod gamepad;
#[cfg(windows)]
pub mod gl;
// Linux 版：EGL／GLX 的探測（測試環境實測 glutin 在兩者都拿不到時 panic）。介面和 Windows 版相同
#[cfg(target_os = "linux")]
#[path = "gl_unix.rs"]
pub mod gl;
#[cfg(windows)]
pub mod hotkey;
#[cfg(windows)]
pub mod instance;
#[cfg(windows)]
pub mod keyboard;
#[cfg(windows)]
pub mod load;
#[cfg(windows)]
pub mod locale;
#[cfg(target_os = "macos")]
mod mac;
// Linux 桌面環境的播放器資訊；算法每個平台都測
#[cfg(any(target_os = "linux", test))]
pub mod mpris;
#[cfg(windows)]
pub mod msgloop;
#[cfg(windows)]
pub mod priority;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod shortcut;
#[cfg(all(windows, feature = "testing"))]
pub mod testing;
#[cfg(windows)]
pub mod theme;
#[cfg(windows)]
pub mod uifont;
#[cfg(windows)]
pub mod volume;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub mod winutil;

/// 檔案類型篩選：顯示名稱與樣式（例：`*.lrc`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<String>,
}

/// 各種對話框共用的選項。
#[derive(Debug, Clone, Default)]
pub struct Common {
    /// 對話框的標題（三語由畫面端翻好再傳進來）。
    pub title: Option<String>,
    /// 確定鈕的文字。
    pub ok_label: Option<String>,
    /// 一開始顯示的資料夾。
    pub folder: Option<PathBuf>,
    /// 作業系統照這個 id 分開記「上次的位置與大小」；不給就和同一個執行檔的其他對話框共用。
    pub client_guid: Option<u128>,
}

#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    pub common: Common,
    pub filters: Vec<Filter>,
    /// 一開始選的篩選（從 0 起）。
    pub filter_index: usize,
    pub file_name: Option<String>,
    pub multi: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SaveOptions {
    pub common: Common,
    pub filters: Vec<Filter>,
    pub filter_index: usize,
    pub file_name: Option<String>,
    /// 使用者沒打副檔名時補上的（不含點）。
    pub default_extension: Option<String>,
    /// 選到已存在的檔時先問（覆寫規則由畫面端決定時關掉）。
    pub overwrite_prompt: bool,
    /// 對話框裡加一個核取方塊：（文字, 一開始有沒有勾）。文字照原樣顯示（`&` 是助記符）。
    pub check: Option<(String, bool)>,
}

/// 另存的結果：路徑與使用者最後選的篩選（從 0 起）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    pub filter_index: usize,
    /// 核取方塊最後有沒有勾（沒有加核取方塊時是 false）
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    /// 這個平台沒有薄層（Linux 用 Qt 的對話框）。
    Unsupported,
    /// 已經有一個對話框開著。
    Busy,
    /// `owner` 不是這個執行緒、這個行程的視窗。
    BadOwner,
    /// 這個執行緒是 MTA，對話框需要 STA。
    WrongApartment,
    /// 作業系統回報的錯誤（HRESULT）。
    Os(i32),
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("這個平台沒有檔案對話框的薄層"),
            Self::Busy => f.write_str("已經有一個檔案對話框開著"),
            Self::BadOwner => f.write_str("父視窗不是這個執行緒的視窗"),
            Self::WrongApartment => f.write_str("這個執行緒不是 STA"),
            Self::Os(hr) => write!(f, "作業系統回報錯誤 0x{:08X}", *hr as u32),
        }
    }
}

impl std::error::Error for ShellError {}

/// 開啟檔案；取消回 `Ok(None)`。`owner` 是父視窗的原生代號（Qt 的 `winId`）。
pub fn open_files(owner: isize, options: &OpenOptions) -> Result<Option<Vec<PathBuf>>, ShellError> {
    #[cfg(windows)]
    {
        win::open_files(owner, options)
    }
    #[cfg(target_os = "macos")]
    {
        mac::open_files(owner, options)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (owner, options);
        Err(ShellError::Unsupported)
    }
}

/// 另存新檔；取消回 `Ok(None)`。
pub fn save_file(owner: isize, options: &SaveOptions) -> Result<Option<Saved>, ShellError> {
    #[cfg(windows)]
    {
        win::save_file(owner, options)
    }
    #[cfg(target_os = "macos")]
    {
        mac::save_file(owner, options)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (owner, options);
        Err(ShellError::Unsupported)
    }
}

/// 選資料夾；取消回 `Ok(None)`。
pub fn pick_folder(owner: isize, options: &Common) -> Result<Option<PathBuf>, ShellError> {
    #[cfg(windows)]
    {
        win::pick_folder(owner, options)
    }
    #[cfg(target_os = "macos")]
    {
        mac::pick_folder(owner, options)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (owner, options);
        Err(ShellError::Unsupported)
    }
}

/// 篩選樣式合成作業系統要的一串（`*.lrc;*.txt`）；樣式裡的 `;` 拿掉，免得被當成分隔。
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "只有 Windows 的檔案對話框用（其他平台只有測試用到）"
    )
)]
pub(crate) fn spec(filter: &Filter) -> String {
    filter
        .patterns
        .iter()
        .map(|p| p.replace(';', ""))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(";")
}

/// 一種檔案類型的副檔名（不含點）；有「全部檔案」的樣式、或沒有樣式時不限（None）。
#[cfg(any(target_os = "macos", test))]
fn extensions(filter: &Filter) -> Option<Vec<String>> {
    let v: Option<Vec<String>> = filter
        .patterns
        .iter()
        .map(|p| {
            let x = p.trim().strip_prefix("*.")?;
            (!x.is_empty() && !x.contains(['*', '?'])).then(|| x.to_owned())
        })
        .collect();
    v.filter(|v| !v.is_empty())
}

/// 拿掉助記符：macOS 沒有這個東西（「儲存(&S)」→「儲存」、「&Save」→「Save」、「&&」→「&」）。
#[cfg(any(target_os = "macos", test))]
fn without_mnemonic(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let (mut out, mut k) = (String::new(), 0);
    while k < c.len() {
        match (c[k], c.get(k + 1), c.get(k + 3)) {
            ('(', Some('&'), Some(')')) => k += 4,
            ('&', Some('&'), _) => {
                out.push('&');
                k += 2;
            }
            ('&', ..) => k += 1,
            (x, ..) => {
                out.push(x);
                k += 1;
            }
        }
    }
    out
}

/// 這個行程的工作列身分（AppUserModelID）：工作列不會把我們的視窗併到 Python 底下，釘選也釘到
/// Karastella。要在建任何視窗之前設。`id` 照系統的規則：不空、最多 128 個字元、不含空白。回傳有沒有設成功。
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn set_app_id(id: &str) -> bool {
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    if !valid_app_id(id) {
        return false;
    }
    let id = windows::core::HSTRING::from(id);
    // SAFETY: id 在呼叫期間活著；只設定本行程的屬性
    unsafe { SetCurrentProcessExplicitAppUserModelID(&id) }.is_ok()
}

/// 其他平台沒有這個概念：什麼都不做。
#[cfg(not(windows))]
#[must_use]
pub fn set_app_id(_id: &str) -> bool {
    false
}

/// 目前的工作列身分（沒設過是 None）。
#[cfg(windows)]
#[must_use]
#[allow(unsafe_code)]
pub fn app_id() -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::GetCurrentProcessExplicitAppUserModelID;
    // SAFETY: 成功時拿到系統配置的字串，讀完用 CoTaskMemFree 還回去
    unsafe {
        let p = GetCurrentProcessExplicitAppUserModelID().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// 其他平台：一律 None。
#[cfg(not(windows))]
#[must_use]
pub fn app_id() -> Option<String> {
    None
}

/// AppUserModelID 的規則（系統文件：最多 128 個字元、不能有空白）。
#[must_use]
pub fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= 128 && !id.chars().any(char::is_whitespace)
}

/// 單調時鐘的毫秒（`QueryPerformanceCounter` 換算）。同一台機器上各行程一致——播放器外掛送的
/// `mono_clock_ms` 用同一個時鐘，桌面歌詞的插值拿它來比。
#[cfg(windows)]
#[must_use]
#[allow(unsafe_code)]
pub fn mono_ms() -> f64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut c, mut f) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        c as f64 * 1000.0 / f as f64
    }
}

/// 單調時鐘的毫秒（Linux、macOS：`clock_gettime(CLOCK_MONOTONIC)`）。同一台機器上各行程一致；
/// 這些平台的播放器外掛送 `mono_clock_ms` 時用同一個時鐘。
#[cfg(unix)]
#[must_use]
#[allow(unsafe_code)]
pub fn mono_ms() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts 是有效、可寫的 timespec；CLOCK_MONOTONIC 在 Linux 與 macOS 10.12 以上都有
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    if rc != 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        ts.tv_sec as f64 * 1000.0 + ts.tv_nsec as f64 / 1_000_000.0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn panel_types_and_labels() {
        let f = |p: &[&str]| {
            super::extensions(&super::Filter {
                name: String::new(),
                patterns: p.iter().map(|x| (*x).to_string()).collect(),
            })
        };
        assert_eq!(
            f(&["*.lrc", "*.srt"]),
            Some(vec!["lrc".into(), "srt".into()])
        );
        // 全部檔案、混著全部檔案、沒有樣式：不限
        for any in [&["*.*"][..], &["*"], &["*.lrc", "*"], &[]] {
            assert_eq!(f(any), None, "{any:?}");
        }
        for (a, b) in [
            ("儲存(&S)", "儲存"),
            ("開啟(&O)…", "開啟…"),
            ("&Save", "Save"),
            ("A && B", "A & B"),
            ("曲名(A)", "曲名(A)"),
            ("", ""),
        ] {
            assert_eq!(super::without_mnemonic(a), b);
        }
    }

    #[test]
    fn app_ids_follow_the_system_rules() {
        assert!(super::valid_app_id("Karastella.Studio"));
        assert!(!super::valid_app_id(""));
        assert!(!super::valid_app_id("Kotonoha Studio"));
        assert!(!super::valid_app_id(&"a".repeat(129)));
        assert!(!super::set_app_id("has space"));
    }

    #[test]
    #[cfg(windows)]
    fn the_app_id_is_set_for_this_process() {
        assert!(super::set_app_id("Kotonoha.Test"));
        assert_eq!(super::app_id().as_deref(), Some("Kotonoha.Test"));
    }

    use super::*;

    #[cfg(any(windows, unix))]
    #[test]
    fn mono_ms_moves_forward_and_is_shared_by_processes() {
        let a = mono_ms();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = mono_ms();
        assert!(a > 0.0 && b - a >= 15.0 && b - a < 2000.0, "{a} {b}");
    }

    #[test]
    fn spec_joins_patterns_and_drops_separators() {
        let f = Filter {
            name: "LRC".into(),
            patterns: vec!["*.lrc".into(), "*.t;xt".into(), ";".into()],
        };
        assert_eq!(spec(&f), "*.lrc;*.txt");
    }

    #[cfg(windows)]
    #[test]
    fn a_missing_owner_is_refused_before_anything_opens() {
        assert_eq!(
            open_files(0, &OpenOptions::default()),
            Err(ShellError::BadOwner)
        );
        assert_eq!(
            save_file(-1, &SaveOptions::default()),
            Err(ShellError::BadOwner)
        );
        assert_eq!(
            pick_folder(12345, &Common::default()),
            Err(ShellError::BadOwner)
        );
    }
}
