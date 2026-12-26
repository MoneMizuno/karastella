//! 資料夾變過沒有的憑據（Windows）：核心的共用走訪（`karastella_core::scan`）用它決定記得的內容能不能沿用。
//!
//! NTFS（與 ReFS）的資料夾裡新增、刪除、改名時，都會更新資料夾自己的「變更時刻」（ChangeTime，和一般看得到的修改日期不同，
//! 複製工具改不到它）。FAT、exFAT 不會更新，網路磁碟的時刻由另一台電腦決定——這些一律回 `None`，每次重讀。
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
    FILE_REMOTE_PROTOCOL_INFO, FileBasicInfo, FileRemoteProtocolInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
};

/// Windows 的時刻從 1601 年算起、單位 100 奈秒；換成 1970 年起的奈秒。
fn unix_ns(t: i64) -> Option<i64> {
    t.checked_sub(116_444_736_000_000_000)?.checked_mul(100)
}

/// 一個資料夾的（上一次變動的時刻（1970 年起的奈秒）, 識別碼）；核對不了的磁碟、打不開時 `None`。
#[must_use]
#[allow(clippy::disallowed_types)] // 只問資料夾的資訊，不讀也不寫內容
pub fn stamp(dir: &Path) -> Option<(i64, u64)> {
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir)
        .ok()?;
    let h = HANDLE(file.as_raw_handle());
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: `h` 在 `file` 活著時有效；兩個結構都是這裡自己的、大小照型別
    unsafe {
        GetFileInformationByHandle(h, &raw mut id).ok()?;
        GetFileInformationByHandleEx(
            h,
            FileBasicInfo,
            (&raw mut basic).cast(),
            u32::try_from(size_of::<FILE_BASIC_INFO>()).ok()?,
        )
        .ok()?;
    }
    if !trusted(dir, id.dwVolumeSerialNumber, h) {
        return None;
    }
    let index = (u64::from(id.nFileIndexHigh) << 32) | u64::from(id.nFileIndexLow);
    Some((unix_ns(basic.ChangeTime)?, index))
}

/// 這個磁碟信不信得過（每個磁碟問一次；路徑的開頭一起當鍵，免得網路磁碟和本機的序號剛好一樣）。
fn trusted(dir: &Path, serial: u32, h: HANDLE) -> bool {
    static SEEN: Mutex<Option<HashMap<(String, u32), bool>>> = Mutex::new(None);
    let head = dir
        .components()
        .next()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default();
    let mut g = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    *g.get_or_insert_default()
        .entry((head, serial))
        .or_insert_with(|| !remote(h) && keeps_times(h))
}

/// 在網路上（只有網路磁碟的檔問得到通訊協定）。
fn remote(h: HANDLE) -> bool {
    let mut info = FILE_REMOTE_PROTOCOL_INFO::default();
    let size = u32::try_from(size_of::<FILE_REMOTE_PROTOCOL_INFO>()).unwrap_or(0);
    // SAFETY: 同 `stamp`
    unsafe {
        GetFileInformationByHandleEx(h, FileRemoteProtocolInfo, (&raw mut info).cast(), size)
            .is_ok()
    }
}

/// 資料夾內容變了就更新變更時刻的檔案系統。
fn keeps_times(h: HANDLE) -> bool {
    let mut name = [0u16; 32];
    // SAFETY: 同 `stamp`；名稱的緩衝區照長度交
    let ok = unsafe { GetVolumeInformationByHandleW(h, None, None, None, None, Some(&mut name)) };
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    ok.is_ok()
        && matches!(
            String::from_utf16_lossy(&name[..end]).as_str(),
            "NTFS" | "ReFS"
        )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn the_stamp_changes_whenever_the_content_does() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("volume-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        // 工作區不在 NTFS 上時沒有憑據可比
        let Some(mut last) = stamp(&dir) else { return };
        assert_eq!(stamp(&dir), Some(last), "沒動過就一樣");
        // 系統的時刻一格約 16 毫秒，同一格裡變兩次看不出來（走訪時靠「剛變過的不沿用」擋掉）：這裡隔開來變
        let tick = || std::thread::sleep(std::time::Duration::from_millis(40));
        let mut changed = |what: &str| {
            let now = stamp(&dir).unwrap();
            assert!(now.0 > last.0 && now.1 == last.1, "{what}");
            last = now;
            tick();
        };
        tick();
        std::fs::write(dir.join("a"), "").unwrap();
        changed("新增檔");
        std::fs::rename(dir.join("a"), dir.join("b")).unwrap();
        changed("改名");
        std::fs::remove_file(dir.join("b")).unwrap();
        changed("刪檔");
        std::fs::create_dir(dir.join("c")).unwrap();
        changed("新增子資料夾");
        // 子資料夾裡面變了，不影響這一層（所以每一層都要各自核對）
        std::fs::write(dir.join("sub/x"), "").unwrap();
        assert_eq!(stamp(&dir), Some(last));
        assert!(stamp(&dir.join("沒有")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
