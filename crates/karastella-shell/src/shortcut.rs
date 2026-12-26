//! 捷徑與登入時啟動（Windows；sandbox-paths §4 的具名例外）。
//!
//! Studio 的「工具 ▸ 修復捷徑…」用這裡：目前使用者的開始功能表 `Programs\`、桌面、`Startup\` 裡**固定的五個檔名**
//! （[`ENTRIES`]）。只在你勾好、按確定之後才寫；只建或刪這五個名字；刪除或取代前先讀捷徑：目標的檔名是
//! Karastella 自己的執行檔才動（[`Status::Other`] 不動）。捷徑帶工作列身分（`Karastella.Studio`／`Karastella.Lyrics`），
//! 和安裝程式建的一樣。

// sandbox-paths §4 的具名例外：這裡寫的是作業系統的捷徑資料夾（經 IShellLink／IPersistFile），不在核心的閘門之內；
// 刪除只刪上面那五個名字、而且先確認是我們的。
#![allow(clippy::disallowed_methods)]
// COM 的呼叫（IShellLink、IPersistFile、IPropertyStore、PROPVARIANT）
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemAlloc, CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath, ShellLink,
};
use windows::core::{GUID, Interface, PCWSTR, PWSTR};

use crate::ShellError;

/// 捷徑放在哪裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// 開始功能表（目前使用者的 `Programs\`）
    Menu,
    Desktop,
    /// 登入時啟動（目前使用者的 `Startup\`）
    Startup,
}

/// 哪一個程式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Studio,
    Lyrics,
}

/// 「修復捷徑」管的五個（登入時啟動只有桌面歌詞）。
pub const ENTRIES: [(Place, App); 5] = [
    (Place::Menu, App::Studio),
    (Place::Menu, App::Lyrics),
    (Place::Desktop, App::Studio),
    (Place::Desktop, App::Lyrics),
    (Place::Startup, App::Lyrics),
];

/// 這一份是不是官方建置（docs/design/branding.md §2；同核心的 `brand::official`）。
fn official() -> bool {
    matches!(option_env!("KARASTELLA_OFFICIAL_BRAND"), Some("1"))
}

impl App {
    #[must_use]
    pub fn exe(self) -> &'static str {
        // 和核心的 `brand::executable` 同一張表（這個套件不依賴核心；測試核對兩邊一致）
        match (official(), self) {
            (true, App::Studio) => "Karastella Studio.exe",
            (true, App::Lyrics) => "Karastella Lyrics.exe",
            (false, App::Studio) => "Lyric Studio.exe",
            (false, App::Lyrics) => "Desktop Lyrics.exe",
        }
    }
    /// 改名前的執行檔名：指向它的捷徑也算我們的（Stale，修復時換成新的；
    /// docs/design/branding.md §3）。
    #[must_use]
    pub fn legacy_exe(self) -> &'static str {
        match self {
            App::Studio => "Kotonoha Studio.exe",
            App::Lyrics => "Kotonoha Lyrics.exe",
        }
    }
    #[must_use]
    pub fn link(self) -> &'static str {
        // 自行建置的版本用自己的名稱：不動正式版的捷徑
        match (official(), self) {
            (true, App::Studio) => "Karastella Studio.lnk",
            (true, App::Lyrics) => "Karastella Lyrics.lnk",
            (false, App::Studio) => "Lyric Studio.lnk",
            (false, App::Lyrics) => "Desktop Lyrics.lnk",
        }
    }
    #[must_use]
    pub fn app_id(self) -> &'static str {
        match self {
            App::Studio => "Karastella.Studio",
            App::Lyrics => "Karastella.Lyrics",
        }
    }
}

/// 一個捷徑現在的樣子。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    /// 指向這個程式資料夾裡的那個執行檔。
    Current,
    /// 指向別處的本程式執行檔（例：舊的安裝位置、改名前的執行檔名）；修復時可以換掉。
    Stale(PathBuf),
    /// 同名、但不是本程式的捷徑：不動。
    Other(PathBuf),
}

struct Apartment(bool);

impl Apartment {
    fn enter() -> Result<Self, ShellError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            // 已經是 MTA：IShellLink 在 MTA 也能用，不必我們結束
            return Ok(Self(false));
        }
        hr.ok().map_err(os)?;
        Ok(Self(true))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn os(e: windows::core::Error) -> ShellError {
    ShellError::Os(e.code().0)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn known(id: &GUID) -> Result<PathBuf, ShellError> {
    let p: PWSTR = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.map_err(os)?;
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0.cast())) };
    Ok(PathBuf::from(s))
}

/// 這個位置的資料夾。
pub fn folder(place: Place) -> Result<PathBuf, ShellError> {
    known(match place {
        Place::Menu => &FOLDERID_Programs,
        Place::Desktop => &FOLDERID_Desktop,
        Place::Startup => &FOLDERID_Startup,
    })
}

/// 這一個捷徑的完整路徑。
pub fn link_path(place: Place, app: App) -> Result<PathBuf, ShellError> {
    Ok(folder(place)?.join(app.link()))
}

/// 讀捷徑的目標（沒有這個檔回 None）。
pub fn read_target(path: &Path) -> Result<Option<PathBuf>, ShellError> {
    if !path.is_file() {
        return Ok(None);
    }
    let _com = Apartment::enter()?;
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let file: IPersistFile = link.cast().map_err(os)?;
    let w = wide(&path.to_string_lossy());
    unsafe { file.Load(PCWSTR(w.as_ptr()), STGM_READ) }.map_err(os)?;
    let mut buf = [0u16; 1024];
    unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0) }.map_err(os)?;
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(Some(PathBuf::from(String::from_utf16_lossy(&buf[..n]))))
}

/// 讀捷徑的工作列身分（測試用；沒有時回 None）。
pub fn read_app_id(path: &Path) -> Result<Option<String>, ShellError> {
    let _com = Apartment::enter()?;
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let file: IPersistFile = link.cast().map_err(os)?;
    let w = wide(&path.to_string_lossy());
    unsafe { file.Load(PCWSTR(w.as_ptr()), STGM_READ) }.map_err(os)?;
    let store: IPropertyStore = link.cast().map_err(os)?;
    let mut v = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.map_err(os)?;
    let inner = unsafe { &v.Anonymous.Anonymous };
    let out = if inner.vt == VT_LPWSTR {
        unsafe { inner.Anonymous.pwszVal.to_string() }.ok()
    } else {
        None
    };
    unsafe {
        let _ = PropVariantClear(&mut v);
    }
    Ok(out)
}

/// 建（或覆寫）捷徑：目標、工作資料夾、工作列身分。
pub fn write(path: &Path, target: &Path, app_id: &str) -> Result<(), ShellError> {
    let _com = Apartment::enter()?;
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let t = wide(&target.to_string_lossy());
    unsafe { link.SetPath(PCWSTR(t.as_ptr())) }.map_err(os)?;
    if let Some(dir) = target.parent() {
        let d = wide(&dir.to_string_lossy());
        unsafe { link.SetWorkingDirectory(PCWSTR(d.as_ptr())) }.map_err(os)?;
    }
    let store: IPropertyStore = link.cast().map_err(os)?;
    // VT_LPWSTR 的字串要用 CoTaskMemAlloc 配；PropVariantClear 會釋放
    let id = wide(app_id);
    let bytes = id.len() * 2;
    let mem = unsafe { CoTaskMemAlloc(bytes) }.cast::<u16>();
    if mem.is_null() {
        return Err(ShellError::Os(-2_147_024_882)); // E_OUTOFMEMORY
    }
    unsafe { std::ptr::copy_nonoverlapping(id.as_ptr(), mem, id.len()) };
    let mut v = PROPVARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(mem);
    }
    let set = unsafe { store.SetValue(&PKEY_AppUserModel_ID, &v) };
    unsafe {
        let _ = PropVariantClear(&mut v);
    }
    set.map_err(os)?;
    unsafe { store.Commit() }.map_err(os)?;
    let file: IPersistFile = link.cast().map_err(os)?;
    let p = wide(&path.to_string_lossy());
    unsafe { file.Save(PCWSTR(p.as_ptr()), true) }.map_err(os)?;
    Ok(())
}

/// 捷徑 `path` 相對於 `program_dir` 裡的 `app` 是什麼狀態。
pub fn status_of(path: &Path, program_dir: &Path, app: App) -> Result<Status, ShellError> {
    // 捷徑檔本身是連結（不是我們建的）：當成別人的，不寫也不刪
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Ok(Status::Other(path.to_path_buf()));
    }
    let Some(target) = read_target(path)? else {
        return Ok(Status::Missing);
    };
    let ours_name = target.file_name().is_some_and(|n| {
        let n = n.to_string_lossy();
        n.eq_ignore_ascii_case(app.exe()) || n.eq_ignore_ascii_case(app.legacy_exe())
    });
    if !ours_name {
        return Ok(Status::Other(target));
    }
    let want = program_dir.join(app.exe());
    if same_path(&target, &want) {
        Ok(Status::Current)
    } else {
        Ok(Status::Stale(target))
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
}

/// 五個捷徑現在的狀態。
pub fn state(program_dir: &Path) -> Result<Vec<(Place, App, Status)>, ShellError> {
    ENTRIES
        .iter()
        .map(|&(place, app)| {
            Ok((
                place,
                app,
                status_of(&link_path(place, app)?, program_dir, app)?,
            ))
        })
        .collect()
}

/// 套用一個：`enable` 時建（不存在或是我們舊的就寫成指向這個程式資料夾；別人的同名捷徑不動），
/// 不要時刪（只刪我們的）。回傳套用後的狀態。
pub fn apply_at(
    path: &Path,
    program_dir: &Path,
    app: App,
    enable: bool,
) -> Result<Status, ShellError> {
    let now = status_of(path, program_dir, app)?;
    match (enable, &now) {
        (_, Status::Other(_)) => Ok(now),
        (true, Status::Current) | (false, Status::Missing) => Ok(now),
        (true, _) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .map_err(|e| ShellError::Os(e.raw_os_error().unwrap_or(-1)))?;
            }
            write(path, &program_dir.join(app.exe()), app.app_id())?;
            status_of(path, program_dir, app)
        }
        (false, _) => {
            std::fs::remove_file(path)
                .map_err(|e| ShellError::Os(e.raw_os_error().unwrap_or(-1)))?;
            Ok(Status::Missing)
        }
    }
}

/// [`apply_at`] 套在作業系統的位置上。
pub fn apply(
    program_dir: &Path,
    place: Place,
    app: App,
    enable: bool,
) -> Result<Status, ShellError> {
    if !ENTRIES.contains(&(place, app)) {
        return Err(ShellError::Unsupported);
    }
    apply_at(&link_path(place, app)?, program_dir, app, enable)
}
