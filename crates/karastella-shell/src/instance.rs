//! 單一執行個體（design/lyrics-ui §8 的安全要求）：Windows 的具名管道。
//!
//! - 名稱 `\\.\pipe\kotonoha-<程式>-<使用者 SID>-<工作階段>`；DACL 只給自己這個使用者、拒絕遠端；
//!   第一個實例用 `FILE_FLAG_FIRST_PIPE_INSTANCE`——名稱已經被佔用時失敗，不跟它共用（作法同 SP8 的 player-bridge）。
//! - 開不了伺服器時改當客戶端：先用 `GetNamedPipeServerProcessId` 確認伺服器是自己這個使用者，才送。
//! - 訊息：一行一則 JSON，帶 `v`（目前 1）；上限 64 KiB；逐則驗證，只收 `activate` 與 `open { path }`。
//! - 收到的訊息排進佇列並設事件（[`Server::event_handle`]）：畫面端用 `QWinEventNotifier` 等它，在主執行緒取出。
//! - 健壯性：重疊 I/O，每個連線最多讀 [`READ_MS`]（連上後不送也不關的程式不會擋住之後的訊息）；
//!   結束時設停止事件、取消進行中的 I/O，再等執行緒結束。

#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_WRITE, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
    PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::PCWSTR;

use crate::ShellError;

/// 一則訊息的大小上限。
pub const MAX_LINE: usize = 64 * 1024;
/// 佇列最多留幾則（畫面端沒來取時不無限長大）。
const MAX_QUEUE: usize = 64;
/// 路徑最長幾個字元（Windows 的長路徑上限）。
const MAX_PATH_CHARS: usize = 32_767;
/// 每個連線最多讀多久（毫秒；暫定，PV-74）：訊息只有一行，送完就關。
pub const READ_MS: u32 = 2000;

/// 收到並驗證過的訊息（Studio 與桌面歌詞之間）。路徑與頁的代號在畫面端照開檔規則、允許清單再驗證。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// 切到前景（桌面歌詞：打開控制面板）。
    Activate,
    /// 開一個檔（照一般「開啟」處理）；`audio`＝一併載入的音檔。
    Open { path: String, audio: Option<String> },
    /// 嵌入在這個音檔裡的歌詞：收的一方自己取出，開成還沒存的新專案（不經通道傳歌詞內容）。
    ImportEmbedded(String),
    /// 開 Studio 選項的那一頁（`workdir`＝變更工作目錄）。
    OpenOptions(String),
    /// 開桌面歌詞設定（到那一頁）。
    OpenSettings(Option<String>),
    /// 設定改了：照設定模組重讀（`config`、`records`、`workdir`；不信任訊息裡的任何值）。
    SettingsChanged(String),
}

/// 頁的代號：1～32 個小寫英文字母、數字、底線。
fn page_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.chars().count() <= MAX_PATH_CHARS
        && !p.contains('\0')
        && std::path::Path::new(p).is_absolute()
}

impl Message {
    fn to_line(&self) -> String {
        let v = match self {
            Message::Activate => serde_json::json!({"v": 1, "type": "activate"}),
            Message::Open { path, audio: None } => {
                serde_json::json!({"v": 1, "type": "open", "path": path})
            }
            Message::Open {
                path,
                audio: Some(a),
            } => {
                serde_json::json!({"v": 1, "type": "open", "path": path, "audio": a})
            }
            Message::ImportEmbedded(a) => {
                serde_json::json!({"v": 1, "type": "import_embedded", "audio": a})
            }
            Message::OpenOptions(p) => {
                serde_json::json!({"v": 1, "type": "open_options", "page": p})
            }
            Message::OpenSettings(None) => serde_json::json!({"v": 1, "type": "open_settings"}),
            Message::OpenSettings(Some(p)) => {
                serde_json::json!({"v": 1, "type": "open_settings", "page": p})
            }
            Message::SettingsChanged(w) => {
                serde_json::json!({"v": 1, "type": "settings_changed", "what": w})
            }
        };
        let mut s = v.to_string();
        s.push('\n');
        s
    }

    /// 送之前自己先照收的一方的規則驗一次（不合的不送）。
    #[must_use]
    pub fn valid(&self) -> bool {
        Message::parse(self.to_line().trim_end().as_bytes()).as_ref() == Some(self)
    }

    /// 驗證一行（不含換行）。看不懂、版本不對、欄位不合都回 None。
    pub fn parse(line: &[u8]) -> Option<Message> {
        if line.len() > MAX_LINE {
            return None;
        }
        let v: serde_json::Value = serde_json::from_slice(line).ok()?;
        let o = v.as_object()?;
        if o.get("v")?.as_i64()? != 1 {
            return None;
        }
        let s = |k: &str| o.get(k).and_then(serde_json::Value::as_str);
        match o.get("type")?.as_str()? {
            "activate" if o.len() == 2 => Some(Message::Activate),
            "open" if o.len() == 3 || (o.len() == 4 && o.contains_key("audio")) => {
                let p = s("path")?;
                let audio = match o.get("audio") {
                    None => None,
                    Some(_) => Some(s("audio").filter(|a| path_ok(a))?.to_string()),
                };
                path_ok(p).then(|| Message::Open {
                    path: p.to_string(),
                    audio,
                })
            }
            "import_embedded" if o.len() == 3 => {
                let a = s("audio")?;
                path_ok(a).then(|| Message::ImportEmbedded(a.to_string()))
            }
            "open_options" if o.len() == 3 => {
                let p = s("page")?;
                page_ok(p).then(|| Message::OpenOptions(p.to_string()))
            }
            "open_settings" if o.len() == 2 => Some(Message::OpenSettings(None)),
            "open_settings" if o.len() == 3 => {
                let p = s("page")?;
                page_ok(p).then(|| Message::OpenSettings(Some(p.to_string())))
            }
            "settings_changed" if o.len() == 3 => {
                let w = s("what")?;
                matches!(w, "config" | "records" | "workdir" | "skin")
                    .then(|| Message::SettingsChanged(w.to_string()))
            }
            _ => None,
        }
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn os(e: windows::core::Error) -> ShellError {
    ShellError::Os(e.code().0)
}

/// 一個行程的使用者 SID 緩衝（TOKEN_USER 開頭）。
pub(crate) fn token_user(process: HANDLE) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 256];
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut tok).ok()?;
        let mut got = 0u32;
        let r = GetTokenInformation(
            tok,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            buf.len() as u32,
            &mut got,
        );
        let _ = CloseHandle(tok);
        r.ok()?;
    }
    Some(buf)
}

pub(crate) fn sid_of(buf: &[u8]) -> PSID {
    // SAFETY: buf 是 GetTokenInformation(TokenUser) 填好的 TOKEN_USER
    unsafe { (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid }
}

/// 自己這個使用者的 SID 字串與工作階段。
pub(crate) fn identity() -> Option<(String, u32)> {
    let buf = token_user(unsafe { GetCurrentProcess() })?;
    unsafe {
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW(sid_of(&buf), &mut s).ok()?;
        let sid = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        let mut session = 0u32;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session).ok()?;
        Some((sid?, session))
    }
}

/// 管道名稱：`\\.\pipe\kotonoha-<程式>-<SID>-<工作階段>`。
pub fn pipe_name(app: &str) -> Option<String> {
    if app.is_empty() || !app.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    identity().map(|(sid, session)| format!(r"\\.\pipe\kotonoha-{app}-{sid}-{session}"))
}

/// 另一個行程是不是自己這個使用者。
fn same_user(pid: u32) -> bool {
    let Some(mine) = token_user(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let theirs = token_user(h);
    unsafe {
        let _ = CloseHandle(h);
    }
    theirs.is_some_and(|t| unsafe { EqualSid(sid_of(&mine), sid_of(&t)) }.is_ok())
}

/// 開一個管道實例（只收、只給自己這個使用者、拒絕遠端）。
fn create_instance(name: &str, first: bool) -> Result<HANDLE, windows::core::Error> {
    let (sid, _) = identity().ok_or_else(windows::core::Error::from_thread)?;
    let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    let n = wide(name);
    let mode = if first {
        PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE
    } else {
        PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED
    };
    let h = unsafe {
        CreateNamedPipeW(
            PCWSTR(n.as_ptr()),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            0,
            MAX_LINE as u32,
            0,
            Some(&sa),
        )
    };
    let err = windows::core::Error::from_thread();
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }
    if h.is_invalid() { Err(err) } else { Ok(h) }
}

struct Shared {
    name: String,
    queue: Mutex<VecDeque<Message>>,
    /// 驗證不過、丟掉的訊息數（記錄用）。
    rejected: Mutex<u64>,
    stop: AtomicBool,
    event: isize,
    /// 手動重設：結束時設起來，等待中的連線與讀取馬上回來
    stop_event: isize,
}

/// 單一執行個體的伺服器（第一個啟動的那一個）。
pub struct Server {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// 當伺服器；名稱已經被佔用（已經有一個在執行，或被別的程式佔走）時回 `Ok(None)`。
    pub fn start(app: &str) -> Result<Option<Server>, ShellError> {
        let name = pipe_name(app).ok_or(ShellError::Unsupported)?;
        let first = match create_instance(&name, true) {
            Ok(h) => h,
            Err(_) => return Ok(None),
        };
        // 自動重設的事件：有訊息時設起來
        let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map_err(os)?;
        let stop_event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(os)?;
        let shared = Arc::new(Shared {
            name,
            queue: Mutex::new(VecDeque::new()),
            rejected: Mutex::new(0),
            stop: AtomicBool::new(false),
            event: event.0 as isize,
            stop_event: stop_event.0 as isize,
        });
        let s = shared.clone();
        let first = first.0 as isize;
        let thread = std::thread::Builder::new()
            .name("kotonoha-instance".into())
            .spawn(move || listen(s, first))
            .map_err(|_| ShellError::Os(-1))?;
        Ok(Some(Server {
            shared,
            thread: Some(thread),
        }))
    }

    /// 給 `QWinEventNotifier` 的事件句柄（有新訊息時被設起來）。
    pub fn event_handle(&self) -> isize {
        self.shared.event
    }

    /// 取出目前排著的訊息。
    pub fn take(&self) -> Vec<Message> {
        self.shared
            .queue
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    /// 驗證不過、丟掉的訊息數。
    pub fn rejected(&self) -> u64 {
        self.shared.rejected.lock().map(|n| *n).unwrap_or(0)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // 等待中的連線與讀取：設停止事件，執行緒取消 I/O 後回來
        unsafe {
            let _ = SetEvent(HANDLE(self.shared.stop_event as *mut c_void));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(self.shared.event as *mut c_void));
            let _ = CloseHandle(HANDLE(self.shared.stop_event as *mut c_void));
        }
    }
}

/// 一個 OVERLAPPED 與它的手動重設事件。
struct Ov(Box<OVERLAPPED>);

impl Ov {
    fn new() -> Option<Ov> {
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.ok()?;
        Some(Ov(Box::new(OVERLAPPED {
            hEvent: event,
            ..Default::default()
        })))
    }

    fn ptr(&self) -> *mut OVERLAPPED {
        (&raw const *self.0).cast_mut()
    }

    /// 等這個 I/O 完成或停止事件、最多 ms；沒完成就取消（等取消完成，之後 OVERLAPPED 才能釋放）。
    /// 回傳傳了幾位元組；沒完成、取消、失敗回 None。
    fn finish(&self, h: HANDLE, stop: HANDLE, ms: u32) -> Option<u32> {
        let r = unsafe { WaitForMultipleObjects(&[self.0.hEvent, stop], false, ms) };
        if r != WAIT_OBJECT_0 {
            unsafe {
                let _ = CancelIoEx(h, Some(self.ptr()));
            }
        }
        let mut n = 0u32;
        let ok = unsafe { GetOverlappedResult(h, self.ptr(), &mut n, true) }.is_ok();
        (ok && r == WAIT_OBJECT_0).then_some(n)
    }
}

impl Drop for Ov {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0.hEvent);
        }
    }
}

/// 等一個連線（直到停止）。
fn wait_connect(h: HANDLE, stop: HANDLE) -> bool {
    let Some(ov) = Ov::new() else {
        return false;
    };
    match unsafe { ConnectNamedPipe(h, Some(ov.ptr())) } {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            ov.finish(h, stop, u32::MAX).is_some()
        }
        Err(_) => false,
    }
}

fn listen(shared: Arc<Shared>, first: isize) {
    let stop = HANDLE(shared.stop_event as *mut c_void);
    let mut current = HANDLE(first as *mut c_void);
    loop {
        let connected = wait_connect(current, stop);
        if shared.stop.load(Ordering::SeqCst) {
            unsafe {
                let _ = DisconnectNamedPipe(current);
                let _ = CloseHandle(current);
            }
            return;
        }
        // 先開下一個實例，再處理這一個（中間沒有空檔讓客戶端撲空）
        let next = create_instance(&shared.name, false);
        if connected {
            handle(&shared, current, stop);
        }
        unsafe {
            let _ = DisconnectNamedPipe(current);
            let _ = CloseHandle(current);
        }
        match next {
            Ok(h) => current = h,
            Err(_) => return,
        }
    }
}

/// 讀一個連線：一行一則，最多 64 KiB（超過就斷開）；整個連線最多讀 [`READ_MS`]。
fn handle(shared: &Shared, h: HANDLE, stop: HANDLE) {
    let deadline = Instant::now() + Duration::from_millis(u64::from(READ_MS));
    let mut acc: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let Some(ov) = Ov::new() else {
            return;
        };
        let r = unsafe { ReadFile(h, Some(&mut buf), None, Some(ov.ptr())) };
        if let Err(e) = &r
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            break;
        }
        let ms = u32::try_from(left.as_millis()).unwrap_or(READ_MS).max(1);
        let got = match ov.finish(h, stop, ms) {
            Some(n) if n > 0 => n,
            _ => break,
        };
        acc.extend_from_slice(&buf[..got as usize]);
        while let Some(pos) = acc.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = acc.drain(..=pos).collect();
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            accept(shared, Message::parse(line));
        }
        if acc.len() > MAX_LINE {
            accept(shared, None);
            return;
        }
    }
}

fn accept(shared: &Shared, m: Option<Message>) {
    match m {
        Some(m) => {
            if let Ok(mut q) = shared.queue.lock()
                && q.len() < MAX_QUEUE
            {
                q.push_back(m);
            }
            unsafe {
                let _ = SetEvent(HANDLE(shared.event as *mut c_void));
            }
        }
        None => {
            if let Ok(mut n) = shared.rejected.lock() {
                *n += 1;
            }
        }
    }
}

/// 客戶端送不出去的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// 沒有在執行的伺服器（等了 `wait` 仍然沒有）。
    NoServer,
    /// 管道的另一端不是自己這個使用者：不送（名稱被別的程式佔走）。
    NotOurs,
    Os(i32),
}

/// 當客戶端送一則訊息給已經在執行的那一個。`activate` 會先允許伺服器切到前景。
pub fn send(app: &str, message: &Message, wait: Duration) -> Result<(), SendError> {
    let name = pipe_name(app).ok_or(SendError::Os(-1))?;
    let n = wide(&name);
    let start = Instant::now();
    let h = loop {
        match unsafe {
            CreateFileW(
                PCWSTR(n.as_ptr()),
                GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        } {
            Ok(h) => break h,
            Err(e) if start.elapsed() < wait => {
                if e.code() == ERROR_PIPE_BUSY.to_hresult() {
                    unsafe {
                        let _ = WaitNamedPipeW(PCWSTR(n.as_ptr()), 200);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                return Err(SendError::NoServer);
            }
            Err(e) => return Err(SendError::Os(e.code().0)),
        }
    };
    let result = (|| {
        let mut pid = 0u32;
        unsafe { GetNamedPipeServerProcessId(h, &mut pid) }
            .map_err(|e| SendError::Os(e.code().0))?;
        if !same_user(pid) {
            return Err(SendError::NotOurs);
        }
        if *message == Message::Activate {
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
            }
        }
        let line = message.to_line();
        if line.len() > MAX_LINE {
            return Err(SendError::Os(-1));
        }
        let mut written = 0u32;
        unsafe { WriteFile(h, Some(line.as_bytes()), Some(&mut written), None) }
            .map_err(|e| SendError::Os(e.code().0))?;
        unsafe {
            let _ = FlushFileBuffers(h);
        }
        Ok(())
    })();
    unsafe {
        let _ = CloseHandle(h);
    }
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_validated() {
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"activate"}"#),
            Some(Message::Activate)
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"open","path":"D:\\a\\b.lrc"}"#),
            Some(Message::Open {
                path: r"D:\a\b.lrc".into(),
                audio: None
            })
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"open","path":"D:\\a.lrc","audio":"E:\\m.flac"}"#),
            Some(Message::Open {
                path: r"D:\a.lrc".into(),
                audio: Some(r"E:\m.flac".into())
            })
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"open_settings","page":"players"}"#),
            Some(Message::OpenSettings(Some("players".into())))
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"open_settings"}"#),
            Some(Message::OpenSettings(None))
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"open_options","page":"workdir"}"#),
            Some(Message::OpenOptions("workdir".into()))
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"settings_changed","what":"records"}"#),
            Some(Message::SettingsChanged("records".into()))
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"settings_changed","what":"skin"}"#),
            Some(Message::SettingsChanged("skin".into()))
        );
        assert_eq!(
            Message::parse(br#"{"v":1,"type":"import_embedded","audio":"E:\\m.flac"}"#),
            Some(Message::ImportEmbedded(r"E:\m.flac".into()))
        );
        for bad in [
            &br#"{"v":2,"type":"activate"}"#[..],
            br#"{"type":"activate"}"#,
            br#"{"v":1,"type":"quit"}"#,
            br#"{"v":1,"type":"activate","x":1}"#,
            br#"{"v":1,"type":"open","path":"relative.lrc"}"#,
            br#"{"v":1,"type":"open","path":""}"#,
            br#"{"v":1,"type":"open"}"#,
            br#"{"v":1,"type":"open","path":"D:\\a.lrc","audio":"rel.flac"}"#,
            br#"{"v":1,"type":"open","path":"D:\\a.lrc","x":"E:\\m.flac"}"#,
            br#"{"v":1,"type":"open_settings","page":"Players"}"#,
            br#"{"v":1,"type":"open_settings","page":"../x"}"#,
            br#"{"v":1,"type":"open_options"}"#,
            br#"{"v":1,"type":"settings_changed","what":"everything"}"#,
            br#"{"v":1,"type":"settings_changed","what":"config","value":1}"#,
            br#"{"v":1,"type":"import_embedded","audio":""}"#,
            b"not json",
            b"[1]",
        ] {
            assert_eq!(
                Message::parse(bad),
                None,
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        let long = format!(
            r#"{{"v":1,"type":"open","path":"D:\\{}"}}"#,
            "a".repeat(MAX_LINE)
        );
        assert_eq!(Message::parse(long.as_bytes()), None);
    }

    #[test]
    fn line_round_trips() {
        for m in [
            Message::Activate,
            Message::Open {
                path: r"C:\x\y z.ktnproj".into(),
                audio: None,
            },
            Message::Open {
                path: r"C:\x\a.lrc".into(),
                audio: Some(r"D:\m\a.flac".into()),
            },
            Message::ImportEmbedded(r"D:\m\a.flac".into()),
            Message::OpenOptions("workdir".into()),
            Message::OpenSettings(None),
            Message::OpenSettings(Some("fonts".into())),
            Message::SettingsChanged("config".into()),
        ] {
            assert!(m.valid());
            let line = m.to_line();
            assert!(line.ends_with('\n'));
            assert_eq!(Message::parse(line.trim_end().as_bytes()), Some(m));
        }
    }

    #[test]
    fn app_names_are_restricted() {
        assert!(pipe_name("Studio").is_none());
        assert!(pipe_name("../x").is_none());
        assert!(pipe_name("").is_none());
    }

    #[test]
    fn a_second_server_is_refused_and_a_client_reaches_the_first() {
        // 用測試專用的程式名稱，不撞到真的 Studio
        let app = "kotonohatest";
        let first = Server::start(app).unwrap().expect("第一個當伺服器");
        assert!(Server::start(app).unwrap().is_none(), "第二個不能當伺服器");
        send(app, &Message::Activate, Duration::from_secs(2)).unwrap();
        send(
            app,
            &Message::Open {
                path: r"D:\w\a.lrc".into(),
                audio: None,
            },
            Duration::from_secs(2),
        )
        .unwrap();
        let t0 = Instant::now();
        let mut got = Vec::new();
        while got.len() < 2 && t0.elapsed() < Duration::from_secs(3) {
            got.extend(first.take());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            got,
            vec![
                Message::Activate,
                Message::Open {
                    path: r"D:\w\a.lrc".into(),
                    audio: None
                }
            ]
        );
        drop(first);
        // 伺服器關掉之後沒有人收
        assert_eq!(
            send(app, &Message::Activate, Duration::from_millis(200)),
            Err(SendError::NoServer)
        );
        // 名稱放出來了：可以再當伺服器
        assert!(Server::start(app).unwrap().is_some());
    }

    fn open_idle(n: &[u16]) -> HANDLE {
        unsafe {
            CreateFileW(
                PCWSTR(n.as_ptr()),
                GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .unwrap()
    }

    /// 連上後不送也不關的程式：最多擋 2 秒，之後的訊息照收；結束時不等它。
    #[test]
    fn an_idle_client_does_not_block_later_messages_or_shutdown() {
        let app = "kotonohaidle";
        let server = Server::start(app).unwrap().expect("伺服器");
        let n = wide(&pipe_name(app).unwrap());
        let idle = open_idle(&n);
        let t0 = Instant::now();
        send(app, &Message::Activate, Duration::from_secs(2)).unwrap();
        let mut got = Vec::new();
        while got.is_empty() && t0.elapsed() < Duration::from_secs(5) {
            got.extend(server.take());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(got, vec![Message::Activate]);
        let waited = t0.elapsed();
        assert!(
            waited < Duration::from_millis(u64::from(READ_MS) + 1000),
            "被不送的連線擋了 {waited:?}"
        );
        // 又一個不送也不關的連線卡在讀取中：結束伺服器不等它
        let idle2 = open_idle(&n);
        std::thread::sleep(Duration::from_millis(100));
        let t = Instant::now();
        drop(server);
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "結束等了 {:?}",
            t.elapsed()
        );
        unsafe {
            let _ = CloseHandle(idle);
            let _ = CloseHandle(idle2);
        }
    }
}
