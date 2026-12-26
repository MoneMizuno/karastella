//! Windows：`IFileOpenDialog`／`IFileSaveDialog`（Common Item Dialog）。

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NOTESTFILECREATE, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
    IFileDialogCustomize, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow};
use windows::core::{GUID, HRESULT, Interface, PCWSTR};

use crate::{Common, Filter, OpenOptions, SaveOptions, Saved, ShellError, spec};

/// 同時只開一個對話框（對話框的訊息迴圈裡，計時器可能又想開一個）。
static OPEN: AtomicBool = AtomicBool::new(false);

struct OneAtATime;

impl OneAtATime {
    fn take() -> Result<Self, ShellError> {
        OPEN.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| ShellError::Busy)
    }
}

impl Drop for OneAtATime {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Release);
    }
}

/// 這個執行緒的 COM（STA）；我們初始化的才由我們結束。
struct Apartment(bool);

impl Apartment {
    fn enter() -> Result<Self, ShellError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == RPC_E_CHANGED_MODE {
            return Err(ShellError::WrongApartment);
        }
        hr.ok().map_err(os)?;
        // S_OK 與 S_FALSE（已經初始化過）都要配一次 CoUninitialize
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

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// `owner` 要是這個行程、這個執行緒的視窗（對話框只能在擁有父視窗的執行緒上強制回應）。
fn owner_hwnd(owner: isize) -> Result<HWND, ShellError> {
    let hwnd = HWND(owner as *mut core::ffi::c_void);
    if owner == 0 || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(ShellError::BadOwner);
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != unsafe { GetCurrentProcessId() } || tid != unsafe { GetCurrentThreadId() } {
        return Err(ShellError::BadOwner);
    }
    Ok(hwnd)
}

fn is_cancel(e: &windows::core::Error) -> bool {
    e.code() == HRESULT::from_win32(ERROR_CANCELLED.0)
}

fn item_path(item: &IShellItem) -> Result<PathBuf, ShellError> {
    unsafe {
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(os)?;
        let path = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
        Ok(path)
    }
}

/// 共用的設定。字串的緩衝區要活到 `Show` 結束，所以收在 `keep`。
fn apply_common(
    dialog: &IFileDialog,
    c: &Common,
    extra: FILEOPENDIALOGOPTIONS,
    keep: &mut Vec<Vec<u16>>,
) -> Result<(), ShellError> {
    unsafe {
        let base = dialog.GetOptions().map_err(os)?;
        // FOS_NOCHANGEDIR：不改行程的目前目錄；FOS_DONTADDTORECENT：不加進「最近使用的項目」
        dialog
            .SetOptions(base | extra | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT)
            .map_err(os)?;
        if let Some(g) = c.client_guid {
            dialog.SetClientGuid(&GUID::from_u128(g)).map_err(os)?;
        }
        if let Some(t) = &c.title {
            keep.push(wide(t));
            dialog
                .SetTitle(PCWSTR(keep.last().map_or(std::ptr::null(), |v| v.as_ptr())))
                .map_err(os)?;
        }
        if let Some(t) = &c.ok_label {
            keep.push(wide(t));
            dialog
                .SetOkButtonLabel(PCWSTR(keep.last().map_or(std::ptr::null(), |v| v.as_ptr())))
                .map_err(os)?;
        }
        if let Some(f) = &c.folder {
            let w = wide_path(f);
            // 資料夾不存在就照作業系統的預設，不算錯
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None)
            {
                dialog.SetFolder(&item).map_err(os)?;
            }
        }
    }
    Ok(())
}

fn apply_filters(
    dialog: &IFileDialog,
    filters: &[Filter],
    index: usize,
    keep: &mut Vec<Vec<u16>>,
) -> Result<(), ShellError> {
    if filters.is_empty() {
        return Ok(());
    }
    let start = keep.len();
    for f in filters {
        keep.push(wide(&f.name));
        keep.push(wide(&spec(f)));
    }
    let specs: Vec<COMDLG_FILTERSPEC> = keep[start..]
        .chunks(2)
        .map(|pair| COMDLG_FILTERSPEC {
            pszName: PCWSTR(pair[0].as_ptr()),
            pszSpec: PCWSTR(pair[1].as_ptr()),
        })
        .collect();
    unsafe {
        dialog.SetFileTypes(&specs).map_err(os)?;
        // 從 1 起
        dialog
            .SetFileTypeIndex((index.min(filters.len() - 1) + 1) as u32)
            .map_err(os)?;
    }
    Ok(())
}

fn set_file_name(
    dialog: &IFileDialog,
    name: &Option<String>,
    keep: &mut Vec<Vec<u16>>,
) -> Result<(), ShellError> {
    if let Some(n) = name {
        keep.push(wide(n));
        unsafe { dialog.SetFileName(PCWSTR(keep.last().map_or(std::ptr::null(), |v| v.as_ptr()))) }
            .map_err(os)?;
    }
    Ok(())
}

/// 顯示；取消回 `Ok(false)`。
fn show(dialog: &IFileDialog, owner: HWND) -> Result<bool, ShellError> {
    let _others = crate::winutil::Shield::new(owner.0 as isize);
    match unsafe { dialog.Show(Some(owner)) } {
        Ok(()) => Ok(true),
        Err(e) if is_cancel(&e) => Ok(false),
        Err(e) => Err(os(e)),
    }
}

pub(crate) fn open_files(
    owner: isize,
    o: &OpenOptions,
) -> Result<Option<Vec<PathBuf>>, ShellError> {
    let hwnd = owner_hwnd(owner)?;
    let _one = OneAtATime::take()?;
    let _com = Apartment::enter()?;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let base: IFileDialog = dialog.cast().map_err(os)?;
    let mut keep = Vec::new();
    let multi = if o.multi {
        FOS_ALLOWMULTISELECT
    } else {
        FILEOPENDIALOGOPTIONS(0)
    };
    apply_common(
        &base,
        &o.common,
        FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | multi,
        &mut keep,
    )?;
    apply_filters(&base, &o.filters, o.filter_index, &mut keep)?;
    set_file_name(&base, &o.file_name, &mut keep)?;
    if !show(&base, hwnd)? {
        return Ok(None);
    }
    let items = unsafe { dialog.GetResults() }.map_err(os)?;
    let n = unsafe { items.GetCount() }.map_err(os)?;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        out.push(item_path(&unsafe { items.GetItemAt(i) }.map_err(os)?)?);
    }
    Ok(Some(out))
}

/// 核取方塊的控制項編號（對話框裡只有這一個自訂的控制項）。
const CHECK_ID: u32 = 1;

pub(crate) fn save_file(owner: isize, o: &SaveOptions) -> Result<Option<Saved>, ShellError> {
    let hwnd = owner_hwnd(owner)?;
    let _one = OneAtATime::take()?;
    let _com = Apartment::enter()?;
    let dialog: IFileSaveDialog =
        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let base: IFileDialog = dialog.cast().map_err(os)?;
    let mut keep = Vec::new();
    // FOS_NOTESTFILECREATE：不在選到的資料夾先建一個測試檔（那可能在工作目錄以外）
    let mut extra = FOS_PATHMUSTEXIST | FOS_NOTESTFILECREATE;
    if o.overwrite_prompt {
        extra |= FOS_OVERWRITEPROMPT;
    }
    apply_common(&base, &o.common, extra, &mut keep)?;
    if !o.overwrite_prompt {
        let opts = unsafe { base.GetOptions() }.map_err(os)?;
        unsafe { base.SetOptions(FILEOPENDIALOGOPTIONS(opts.0 & !FOS_OVERWRITEPROMPT.0)) }
            .map_err(os)?;
    }
    apply_filters(&base, &o.filters, o.filter_index, &mut keep)?;
    set_file_name(&base, &o.file_name, &mut keep)?;
    if let Some(ext) = &o.default_extension {
        keep.push(wide(ext.trim_start_matches('.')));
        unsafe {
            base.SetDefaultExtension(PCWSTR(keep.last().map_or(std::ptr::null(), |v| v.as_ptr())))
        }
        .map_err(os)?;
    }
    let custom: Option<IFileDialogCustomize> = match &o.check {
        Some((label, on)) => {
            let c: IFileDialogCustomize = base.cast().map_err(os)?;
            keep.push(wide(label));
            let label = PCWSTR(keep.last().map_or(std::ptr::null(), |v| v.as_ptr()));
            unsafe { c.AddCheckButton(CHECK_ID, label, *on) }.map_err(os)?;
            Some(c)
        }
        None => None,
    };
    if !show(&base, hwnd)? {
        return Ok(None);
    }
    let checked = match &custom {
        Some(c) => unsafe { c.GetCheckButtonState(CHECK_ID) }
            .map_err(os)?
            .as_bool(),
        None => false,
    };
    let path = item_path(&unsafe { base.GetResult() }.map_err(os)?)?;
    let index = if o.filters.is_empty() {
        0
    } else {
        (unsafe { base.GetFileTypeIndex() }.map_err(os)?.max(1) - 1) as usize
    };
    Ok(Some(Saved {
        path,
        filter_index: index,
        checked,
    }))
}

pub(crate) fn pick_folder(owner: isize, c: &Common) -> Result<Option<PathBuf>, ShellError> {
    let hwnd = owner_hwnd(owner)?;
    let _one = OneAtATime::take()?;
    let _com = Apartment::enter()?;
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(os)?;
    let base: IFileDialog = dialog.cast().map_err(os)?;
    let mut keep = Vec::new();
    apply_common(&base, c, FOS_PICKFOLDERS | FOS_PATHMUSTEXIST, &mut keep)?;
    if !show(&base, hwnd)? {
        return Ok(None);
    }
    Ok(Some(item_path(&unsafe { base.GetResult() }.map_err(os)?)?))
}
