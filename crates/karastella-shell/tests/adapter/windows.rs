//! `adapter_client` 測試的 Windows 部分：載入 MinGW 編的 DLL、假伺服器的通道（具名管道）、伺服器的身分。

use std::ffi::{CStr, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL,
    LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::{
    CREATE_RESTRICTED_TOKEN_FLAGS, CreateRestrictedToken, GetLengthSid, GetTokenInformation, PSID,
    RevertToSelf, SECURITY_IMPERSONATION_LEVEL, SID_AND_ATTRIBUTES, SecurityIdentification,
    SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenImpersonationLevel, TokenIntegrityLevel,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, ImpersonateNamedPipeClient,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateEventW, CreateProcessAsUserW, GetCurrentProcess,
    GetCurrentThread, OpenProcessToken, OpenThreadToken, PROCESS_INFORMATION, STARTUPINFOW,
    TerminateProcess, WaitForSingleObject,
};
use windows::core::{PCSTR, PCWSTR, PWSTR};

use super::{Got, trusted};

/// winnt.h 的 SE_GROUP_INTEGRITY（windows crate 放在另一個功能裡）
const SE_GROUP_INTEGRITY: u32 = 0x20;

fn dll() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/adapters/client/karastella_bridge.dll");
    assert!(
        p.is_file(),
        "找不到 {}；先執行 cargo xtask check（它會用 MinGW 編好外掛的共用用戶端）",
        p.display()
    );
    p
}

/// 用戶端匯出的函式。
pub fn symbol(name: &CStr) -> *const c_void {
    static MODULE: OnceLock<usize> = OnceLock::new();
    let m = *MODULE.get_or_init(|| {
        let path = wide(&dll().to_string_lossy());
        unsafe { LoadLibraryW(PCWSTR(path.as_ptr())) }
            .expect("載入用戶端")
            .0 as usize
    });
    let m = windows::Win32::Foundation::HMODULE(m as *mut c_void);
    unsafe { GetProcAddress(m, PCSTR(name.as_ptr().cast())) }
        .unwrap_or_else(|| panic!("沒有匯出 {name:?}")) as *const c_void
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 每個測試自己的管道名稱。
pub fn test_pipe() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        r"\\.\pipe\karastella-client-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )
}

struct Ov {
    ov: Box<OVERLAPPED>,
}

impl Ov {
    fn new() -> Ov {
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap();
        let mut ov = Box::new(OVERLAPPED::default());
        ov.hEvent = event;
        Ov { ov }
    }
}

impl Drop for Ov {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ov.hEvent);
        }
    }
}

/// 假伺服器的通道：重疊 I/O 的單一管道實例。
pub struct Channel {
    h: HANDLE,
}

impl Channel {
    /// `buffer`：管道兩個方向的緩衝區大小（小的話對方很快就寫不進來）。
    pub fn new(name: &str, buffer: u32) -> Channel {
        let n = wide(name);
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(n.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                buffer,
                buffer,
                0,
                None,
            )
        };
        assert!(!h.is_invalid());
        Channel { h }
    }

    /// 等用戶端連上（最多 ms）。
    pub fn accept(&mut self, ms: u32) -> bool {
        let ov = Ov::new();
        let r = unsafe { ConnectNamedPipe(self.h, Some(&raw const *ov.ov as *mut OVERLAPPED)) };
        match r {
            Ok(()) => true,
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let ok = unsafe { WaitForSingleObject(ov.ov.hEvent, ms) } == WAIT_OBJECT_0;
                if !ok {
                    unsafe {
                        let _ = CancelIoEx(self.h, Some(&raw const *ov.ov));
                    }
                }
                let mut n = 0u32;
                let done = unsafe { GetOverlappedResult(self.h, &raw const *ov.ov, &mut n, true) };
                ok && done.is_ok()
            }
            Err(e) => panic!("ConnectNamedPipe：{e}"),
        }
    }

    /// 讀一段（最多 ms）。
    pub fn read(&mut self, ms: u32) -> Got {
        let ov = Ov::new();
        let mut buf = vec![0u8; 8192];
        let r = unsafe {
            ReadFile(
                self.h,
                Some(&mut buf),
                None,
                Some(&raw const *ov.ov as *mut OVERLAPPED),
            )
        };
        if let Err(e) = &r
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Got::Broken;
        }
        if unsafe { WaitForSingleObject(ov.ov.hEvent, ms) } != WAIT_OBJECT_0 {
            unsafe {
                let _ = CancelIoEx(self.h, Some(&raw const *ov.ov));
            }
        }
        let mut n = 0u32;
        match unsafe { GetOverlappedResult(self.h, &raw const *ov.ov, &mut n, true) } {
            Ok(()) => {
                buf.truncate(n as usize);
                Got::Data(buf)
            }
            Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => Got::Broken,
            Err(_) => Got::Nothing,
        }
    }

    pub fn write(&self, data: &[u8]) {
        let ov = Ov::new();
        let r = unsafe {
            WriteFile(
                self.h,
                Some(data),
                None,
                Some(&raw const *ov.ov as *mut OVERLAPPED),
            )
        };
        if let Err(e) = r {
            assert_eq!(e.code(), ERROR_IO_PENDING.to_hresult(), "{e}");
        }
        let mut n = 0u32;
        unsafe { GetOverlappedResult(self.h, &raw const *ov.ov, &mut n, true) }.unwrap();
        assert_eq!(n as usize, data.len());
    }

    /// 斷掉這個連線（之後可以再 accept）。
    pub fn disconnect(&mut self) {
        unsafe {
            let _ = DisconnectNamedPipe(self.h);
        }
    }

    /// 開管道時帶了 SQOS：伺服器只拿得到「識別」等級（要先讀過資料）。
    pub fn check_client_identity(&self) {
        assert_eq!(self.client_impersonation_level(), SecurityIdentification);
    }

    /// 模擬用戶端，讀它的模擬等級（要先讀過資料）。
    fn client_impersonation_level(&self) -> SECURITY_IMPERSONATION_LEVEL {
        unsafe {
            ImpersonateNamedPipeClient(self.h).unwrap();
            let mut tok = HANDLE::default();
            let r = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut tok);
            let mut level = SECURITY_IMPERSONATION_LEVEL::default();
            if r.is_ok() {
                let mut got = 0u32;
                let _ = GetTokenInformation(
                    tok,
                    TokenImpersonationLevel,
                    Some(std::ptr::from_mut(&mut level).cast()),
                    u32::try_from(size_of::<SECURITY_IMPERSONATION_LEVEL>()).unwrap(),
                    &mut got,
                );
                let _ = CloseHandle(tok);
            }
            RevertToSelf().unwrap();
            r.unwrap();
            level
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        unsafe {
            let _ = DisconnectNamedPipe(self.h);
            let _ = CloseHandle(self.h);
        }
    }
}

/// 低完整性等級的行程（暫停狀態建立，不執行任何程式碼；測完就結束它）。
fn low_integrity_process() -> PROCESS_INFORMATION {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
            &mut tok,
        )
        .unwrap();
        let mut restricted = HANDLE::default();
        CreateRestrictedToken(
            tok,
            CREATE_RESTRICTED_TOKEN_FLAGS(0),
            None,
            None,
            None,
            &mut restricted,
        )
        .unwrap();
        let _ = CloseHandle(tok);
        let mut sid = PSID::default();
        let low = wide("S-1-16-4096");
        ConvertStringSidToSidW(PCWSTR(low.as_ptr()), &mut sid).unwrap();
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: SE_GROUP_INTEGRITY,
            },
        };
        SetTokenInformation(
            restricted,
            TokenIntegrityLevel,
            std::ptr::from_ref(&label).cast(),
            u32::try_from(size_of::<TOKEN_MANDATORY_LABEL>()).unwrap() + GetLengthSid(sid),
        )
        .unwrap();
        let _ = LocalFree(Some(HLOCAL(sid.0)));
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let exe = wide(&format!(r"{root}\System32\cmd.exe"));
        let si = STARTUPINFOW {
            cb: u32::try_from(size_of::<STARTUPINFOW>()).unwrap(),
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessAsUserW(
            Some(restricted),
            PCWSTR(exe.as_ptr()),
            None::<PWSTR>,
            None,
            None,
            false,
            CREATE_SUSPENDED | CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &raw const si,
            &raw mut pi,
        )
        .unwrap();
        let _ = CloseHandle(restricted);
        pi
    }
}

#[test]
fn server_must_be_the_same_user_at_no_lower_integrity() {
    assert!(trusted(std::process::id()));
    // System（pid 4）：別的使用者
    assert!(!trusted(4));
    // 不存在的行程
    assert!(!trusted(0xFFFF_FFF0));
    // 同一個使用者、但完整性等級較低
    let pi = low_integrity_process();
    let low = trusted(pi.dwProcessId);
    unsafe {
        let _ = TerminateProcess(pi.hProcess, 0);
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    assert!(!low, "低完整性的行程不可以當伺服器");
}
