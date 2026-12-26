//! player-bridge 的伺服器（Windows 的具名管道）。協定本身在核心的 `bridge`（這裡只搬位元組）。
//!
//! - 名稱 `\\.\pipe\karastella-bridge-<SID>-<工作階段>`（SP8）；雙向（`PIPE_ACCESS_DUPLEX`）、重疊 I/O；DACL 只給自己這個
//!   使用者、`PIPE_REJECT_REMOTE_CLIENTS`；第一個實例 `FILE_FLAG_FIRST_PIPE_INSTANCE`（名稱被先佔時 [`Error::Taken`]）。
//! - 最多 [`MAX_INSTANCES`] 個實例（8 個外掛＋1 個只用來回「忙碌」）；第 10 個連線的外掛拿到 `ERROR_PIPE_BUSY`。
//! - **驗證外掛**：讀到第一行之後，在同一條執行緒上 `ImpersonateNamedPipeClient` 取得對方的 SID、隨即 `RevertToSelf`；
//!   不是自己這個使用者就回報 [`Incoming::WrongUser`]（不交出那一行）。pid 用 `GetNamedPipeClientProcessId`，只用來辨認與記錄。
//! - 每個連線一條執行緒：讀用重疊 I/O、每 [`SLICE_MS`] 看一次要不要寫、要不要停；寫的期限 1 秒、逾時就斷線。
//! - 框幀：一行最多 [`MAX_LINE`] 位元組；超過的丟到下一個 `\n` 為止，交出 [`Incoming::Oversized`]（協定那一層算框幀錯誤）。
//! - 收到的事件經 `mpsc` 交給呼叫端（綁定層的執行緒，它把它們交給核心的 `Hub`）。

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED,
    HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, PSECURITY_DESCRIPTOR, RevertToSelf, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
    ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    ImpersonateNamedPipeClient, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentThread, OpenThreadToken, SetEvent,
    WaitForSingleObject,
};
use windows::core::PCWSTR;

use crate::instance::{identity, sid_of, token_user, wide};

/// 一行最多幾位元組（和核心的 `bridge::MAX_LINE` 相同）。
pub const MAX_LINE: usize = 64 * 1024;
/// 同時最多幾個管道實例（8 個連線＋1 個只回 busy；暫定，PV-69）。
pub const MAX_INSTANCES: u32 = 9;
/// 連線執行緒每幾毫秒看一次要寫的與要不要停。
pub const SLICE_MS: u32 = 50;
/// 寫一則的期限（毫秒）。
pub const WRITE_MS: u32 = 1_000;
/// 「送完再關」等對方讀走或斷線的期限（毫秒）。
pub const CLOSE_MS: u64 = 1_000;

/// 收到的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// 連上了（pid 是作業系統回報的）。
    Connected { id: u64, pid: u32 },
    /// 一行（不含 `\n`）。
    Line { id: u64, data: Vec<u8> },
    /// 一行超過上限（丟掉了）。
    Oversized { id: u64 },
    /// 對方不是自己這個使用者（那一行沒有交出）。
    WrongUser { id: u64 },
    /// 斷線了。
    Gone { id: u64 },
}

/// 開不起來的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 名稱被別的程式先佔了（桌面歌詞提示「通道被其他程式佔用」）。
    Taken,
    Os(i32),
}

enum Cmd {
    Send(Vec<u8>),
    /// 送完已排的、等對方讀走或斷線後關閉。
    Close,
    /// 立刻斷線。
    Disconnect,
}

struct Shared {
    name: String,
    stop: AtomicBool,
    /// 停止時叫醒等待中的 ConnectNamedPipe。
    stop_event: isize,
    next_id: AtomicU64,
    cmds: Mutex<HashMap<u64, Sender<Cmd>>>,
    tx: Mutex<Sender<Incoming>>,
    live: Mutex<u32>,
}

/// player-bridge 的伺服器。
pub struct Server {
    shared: Arc<Shared>,
    rx: Receiver<Incoming>,
    listener: Option<JoinHandle<()>>,
}

fn os(e: &windows::core::Error) -> Error {
    Error::Os(e.code().0)
}

/// 管道名稱：`\\.\pipe\karastella-bridge-<SID>-<工作階段>`。
#[must_use]
pub fn pipe_name() -> Option<String> {
    identity().map(|(sid, session)| format!(r"\\.\pipe\karastella-bridge-{sid}-{session}"))
}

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
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    let n = wide(name);
    let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let h = unsafe {
        CreateNamedPipeW(
            PCWSTR(n.as_ptr()),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MAX_INSTANCES,
            u32::try_from(MAX_LINE).unwrap_or(0),
            u32::try_from(MAX_LINE).unwrap_or(0),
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

/// 一個手動重設的事件與 OVERLAPPED。
struct Ov {
    ov: Box<OVERLAPPED>,
    event: HANDLE,
}

impl Ov {
    fn new() -> Option<Ov> {
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.ok()?;
        let mut ov = Box::new(OVERLAPPED::default());
        ov.hEvent = event;
        Some(Ov { ov, event })
    }
}

impl Drop for Ov {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

impl Server {
    /// 開始監聽（協定的管道名稱，[`pipe_name`]）。
    pub fn start() -> Result<Server, Error> {
        let name = pipe_name().ok_or(Error::Os(-1))?;
        Self::start_named(&name)
    }

    /// 用指定的管道名稱開始監聽：測試用，免得和正在執行的桌面歌詞搶同一個名稱
    /// （使用者開著桌面歌詞時，端到端測試開不起來）。權限與 [`Server::start`] 相同。
    pub fn start_named(name: &str) -> Result<Server, Error> {
        let name = name.to_owned();
        let first = create_instance(&name, true).map_err(|_| Error::Taken)?;
        let stop_event =
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|e| os(&e))?;
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            name,
            stop: AtomicBool::new(false),
            stop_event: stop_event.0 as isize,
            next_id: AtomicU64::new(1),
            cmds: Mutex::new(HashMap::new()),
            tx: Mutex::new(tx),
            live: Mutex::new(0),
        });
        let s = shared.clone();
        let first = first.0 as isize;
        let listener = std::thread::Builder::new()
            .name("karastella-bridge".into())
            .spawn(move || listen(&s, first))
            .map_err(|_| Error::Os(-1))?;
        Ok(Server {
            shared,
            rx,
            listener: Some(listener),
        })
    }

    /// 等事件，最多 `timeout`；回傳這段時間收到的全部。
    pub fn recv(&self, timeout: Duration) -> Vec<Incoming> {
        let mut out = Vec::new();
        match self.rx.recv_timeout(timeout) {
            Ok(e) => out.push(e),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return out,
        }
        while let Ok(e) = self.rx.try_recv() {
            out.push(e);
        }
        out
    }

    fn cmd(&self, id: u64, c: Cmd) {
        if let Ok(m) = self.shared.cmds.lock()
            && let Some(tx) = m.get(&id)
        {
            let _ = tx.send(c);
        }
    }

    /// 送一行（含 `\n`）。
    pub fn send(&self, id: u64, line: Vec<u8>) {
        self.cmd(id, Cmd::Send(line));
    }

    /// 送完已排的再關（等對方讀走或斷線，最多 1 秒）。
    pub fn close(&self, id: u64) {
        self.cmd(id, Cmd::Close);
    }

    /// 立刻斷線。
    pub fn disconnect(&self, id: u64) {
        self.cmd(id, Cmd::Disconnect);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        unsafe {
            let _ = SetEvent(HANDLE(self.shared.stop_event as *mut c_void));
        }
        if let Ok(m) = self.shared.cmds.lock() {
            for tx in m.values() {
                let _ = tx.send(Cmd::Disconnect);
            }
        }
        if let Some(t) = self.listener.take() {
            let _ = t.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(self.shared.stop_event as *mut c_void));
        }
    }
}

fn emit(shared: &Shared, e: Incoming) {
    if let Ok(tx) = shared.tx.lock() {
        let _ = tx.send(e);
    }
}

/// 監聽：等連線（重疊 I/O，停止時被叫醒）、交給連線執行緒、再開下一個實例。
fn listen(shared: &Arc<Shared>, first: isize) {
    let mut current = Some(HANDLE(first as *mut c_void));
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    let stop = HANDLE(shared.stop_event as *mut c_void);
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Some(h) = current.take().or_else(|| {
            // 實例用完（9 個都在用）：等一下再試
            match create_instance(&shared.name, false) {
                Ok(h) => Some(h),
                Err(_) => {
                    unsafe {
                        let _ = WaitForSingleObject(stop, 200);
                    }
                    None
                }
            }
        }) else {
            continue;
        };
        let Some(mut ov) = Ov::new() else { break };
        let connected = match unsafe { ConnectNamedPipe(h, Some(&raw mut *ov.ov)) } {
            Ok(()) => true,
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let handles = [ov.event, stop];
                let r = unsafe {
                    windows::Win32::System::Threading::WaitForMultipleObjects(
                        &handles,
                        false,
                        u32::MAX,
                    )
                };
                if r == WAIT_OBJECT_0 {
                    let mut n = 0u32;
                    unsafe { GetOverlappedResult(h, &raw const *ov.ov, &mut n, false) }.is_ok()
                } else {
                    unsafe {
                        let _ = CancelIoEx(h, Some(&raw const *ov.ov));
                        let mut n = 0u32;
                        let _ = GetOverlappedResult(h, &raw const *ov.ov, &mut n, true);
                    }
                    false
                }
            }
            Err(_) => false,
        };
        drop(ov);
        if !connected || shared.stop.load(Ordering::SeqCst) {
            unsafe {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
            continue;
        }
        let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (ctx, crx) = channel();
        if let Ok(mut m) = shared.cmds.lock() {
            m.insert(id, ctx);
        }
        if let Ok(mut n) = shared.live.lock() {
            *n += 1;
        }
        let s = shared.clone();
        let raw = h.0 as isize;
        match std::thread::Builder::new()
            .name(format!("karastella-bridge-{id}"))
            .spawn(move || serve(&s, id, raw, &crx))
        {
            Ok(t) => workers.push(t),
            Err(_) => unsafe {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            },
        }
        workers.retain(|t| !t.is_finished());
    }
    for t in workers {
        let _ = t.join();
    }
}

/// 對方（已讀過資料的管道）的使用者是不是自己。
fn client_is_us(h: HANDLE) -> bool {
    let Some(mine) = token_user(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    if unsafe { ImpersonateNamedPipeClient(h) }.is_err() {
        return false;
    }
    let mut buf = vec![0u8; 256];
    let mut ok = false;
    unsafe {
        let mut tok = HANDLE::default();
        if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut tok).is_ok() {
            let mut got = 0u32;
            if GetTokenInformation(
                tok,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                u32::try_from(buf.len()).unwrap_or(0),
                &mut got,
            )
            .is_ok()
            {
                ok = EqualSid(sid_of(&mine), sid_of(&buf)).is_ok();
            }
            let _ = CloseHandle(tok);
        }
        // 一定要回到自己（不管上面成不成功）
        let _ = RevertToSelf();
    }
    ok
}

/// 寫一則（重疊 I/O，期限 [`WRITE_MS`]）；逾時就取消、回傳 false。
fn write_all(h: HANDLE, data: &[u8]) -> bool {
    let Some(mut ov) = Ov::new() else {
        return false;
    };
    let r = unsafe { WriteFile(h, Some(data), None, Some(&raw mut *ov.ov)) };
    let ok = match r {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            if unsafe { WaitForSingleObject(ov.event, WRITE_MS) } == WAIT_OBJECT_0 {
                true
            } else {
                unsafe {
                    let _ = CancelIoEx(h, Some(&raw const *ov.ov));
                }
                false
            }
        }
        Err(_) => false,
    };
    let mut n = 0u32;
    let done = unsafe { GetOverlappedResult(h, &raw const *ov.ov, &mut n, true) }.is_ok();
    ok && done && n as usize == data.len()
}

/// 一個連線。
fn serve(shared: &Arc<Shared>, id: u64, raw: isize, cmds: &Receiver<Cmd>) {
    let h = HANDLE(raw as *mut c_void);
    let mut pid = 0u32;
    unsafe {
        let _ = GetNamedPipeClientProcessId(h, &mut pid);
    }
    emit(shared, Incoming::Connected { id, pid });
    let mut acc: Vec<u8> = Vec::new();
    let mut skipping = false;
    let mut verified = false;
    let mut buf = vec![0u8; 4096];
    let mut closing: Option<Instant> = None;
    'outer: loop {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        // 要寫的、要關的
        while let Ok(c) = cmds.try_recv() {
            match c {
                Cmd::Send(data) => {
                    if !write_all(h, &data) {
                        break 'outer;
                    }
                }
                Cmd::Close => {
                    unsafe {
                        let _ = FlushFileBuffers(h);
                    }
                    closing.get_or_insert_with(Instant::now);
                }
                Cmd::Disconnect => break 'outer,
            }
        }
        if let Some(t) = closing
            && t.elapsed() > Duration::from_millis(CLOSE_MS)
        {
            break;
        }
        // 讀（重疊 I/O，等一小段）
        let Some(mut ov) = Ov::new() else { break };
        let r = unsafe { ReadFile(h, Some(&mut buf), None, Some(&raw mut *ov.ov)) };
        let mut n = 0u32;
        let got = match r {
            Ok(()) => unsafe { GetOverlappedResult(h, &raw const *ov.ov, &mut n, false) }.is_ok(),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                if unsafe { WaitForSingleObject(ov.event, SLICE_MS) } == WAIT_TIMEOUT {
                    unsafe {
                        let _ = CancelIoEx(h, Some(&raw const *ov.ov));
                    }
                }
                match unsafe { GetOverlappedResult(h, &raw const *ov.ov, &mut n, true) } {
                    Ok(()) => true,
                    Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => break,
                    Err(e) if e.code() == ERROR_IO_INCOMPLETE.to_hresult() => false,
                    // 取消（逾時）：沒有資料，繼續
                    Err(_) => {
                        if n == 0 {
                            continue;
                        }
                        true
                    }
                }
            }
            Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => break,
            Err(_) => break,
        };
        drop(ov);
        if !got || n == 0 {
            continue;
        }
        if closing.is_some() {
            // 關閉中：讀到的丟掉，只等對方斷線
            continue;
        }
        acc.extend_from_slice(&buf[..n as usize]);
        loop {
            if let Some(pos) = acc.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = acc.drain(..=pos).collect();
                if skipping {
                    skipping = false;
                    continue;
                }
                let line = line.strip_suffix(b"\n").unwrap_or(&line).to_vec();
                // 這一行的 \n 和「超過上限」落在同一次讀到的資料裡：照樣當過長
                if line.len() > MAX_LINE {
                    emit(shared, Incoming::Oversized { id });
                    continue;
                }
                if !verified {
                    if !client_is_us(h) {
                        emit(shared, Incoming::WrongUser { id });
                        closing = Some(Instant::now());
                        acc.clear();
                        break;
                    }
                    verified = true;
                }
                emit(shared, Incoming::Line { id, data: line });
            } else {
                if acc.len() > MAX_LINE {
                    acc.clear();
                    if !skipping {
                        skipping = true;
                        emit(shared, Incoming::Oversized { id });
                    }
                }
                break;
            }
        }
    }
    unsafe {
        let _ = CancelIoEx(h, None);
        let _ = DisconnectNamedPipe(h);
        let _ = CloseHandle(h);
    }
    if let Ok(mut m) = shared.cmds.lock() {
        m.remove(&id);
    }
    if let Ok(mut n) = shared.live.lock() {
        *n = n.saturating_sub(1);
    }
    emit(shared, Incoming::Gone { id });
}
