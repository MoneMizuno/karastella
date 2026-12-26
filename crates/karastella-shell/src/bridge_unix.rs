//! player-bridge 的伺服器（Linux／Android；plugin-ipc §2：Unix 抽象命名空間 socket）。協定本身在核心的 `bridge`
//! （這裡只搬位元組）；對外的介面（[`Server`]、[`Incoming`]、[`Error`]、[`pipe_name`]）和 Windows 版（具名管道）相同，
//! 呼叫端（`karastella-ui-slint` 的 `hubsvc`）不必分平台。
//!
//! - 名稱：抽象命名空間的 `karastella-bridge-<uid>`（不產生檔案；用完自動消失）。已經有人在聽時 [`Error::Taken`]。
//!   Android 上同一個 App 的兩個行程（主 App 的播放器、`:overlay` 的浮動歌詞）同一個 uid。
//! - **驗證連線者**：`SO_PEERCRED` 取得對方的 uid、pid；uid 不是自己時，在讀到第一行（或第一個過長的行）時回報
//!   [`Incoming::WrongUser`] 並馬上斷線——那一行與之後的都不交出（只擋第一行的話，之後的行會照常交出）。
//!   pid 只用來辨認與記錄。
//! - 最多 [`MAX_CONN`] 個連線（8 個外掛）；再多的接起來馬上關掉（對方讀到 EOF；Windows 版是 `ERROR_PIPE_BUSY`）。
//! - 每個連線一條執行緒：讀的逾時 [`SLICE_MS`]，每一輪看要不要寫、要不要停；寫的期限 [`WRITE_MS`]、逾時就斷線。
//! - 框幀：一行最多 [`MAX_LINE`] 位元組；超過的丟到下一個 `\n` 為止，交出 [`Incoming::Oversized`]。
//! - macOS 沒有抽象命名空間，要用 socket 檔與相應的沙箱例外（plugin-ipc §2），目前不支援。

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(target_os = "android")]
use std::os::android::net::SocketAddrExt;
#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;

/// 一行最多幾位元組（和核心的 `bridge::MAX_LINE` 相同）。
pub const MAX_LINE: usize = 64 * 1024;
/// 同時最多幾個連線（和 Windows 版的 8 個外掛相同；PV-69）。
pub const MAX_CONN: usize = 8;
/// 連線執行緒每幾毫秒看一次要寫的與要不要停。
pub const SLICE_MS: u64 = 50;
/// 寫一則的期限（毫秒）。
pub const WRITE_MS: u64 = 1_000;
/// 「送完再關」等對方斷線的期限（毫秒）。
pub const CLOSE_MS: u64 = 1_000;

/// 收到的事件（和 Windows 版相同）。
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

/// 開不起來的原因（和 Windows 版相同）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 名稱被別的程式先佔了。
    Taken,
    Os(i32),
}

enum Cmd {
    Send(Vec<u8>),
    /// 送完已排的、等對方斷線（最多 [`CLOSE_MS`]）後關閉。
    Close,
    /// 立刻斷線。
    Disconnect,
}

struct Shared {
    stop: AtomicBool,
    next_id: AtomicU64,
    live: AtomicUsize,
    cmds: Mutex<HashMap<u64, Sender<Cmd>>>,
    tx: Mutex<Sender<Incoming>>,
}

/// player-bridge 的伺服器。
pub struct Server {
    shared: Arc<Shared>,
    rx: Receiver<Incoming>,
    listener: Option<JoinHandle<()>>,
}

fn os(e: &std::io::Error) -> Error {
    Error::Os(e.raw_os_error().unwrap_or(-1))
}

/// 自己的 uid。
fn my_uid() -> u32 {
    // SAFETY: getuid 沒有參數、不會失敗
    unsafe { libc::getuid() }
}

/// 名稱：抽象命名空間的 `karastella-bridge-<uid>`。
#[must_use]
pub fn pipe_name() -> Option<String> {
    Some(format!("karastella-bridge-{}", my_uid()))
}

/// 連線者的（uid, pid）（`SO_PEERCRED`）。
fn peer_cred(s: &UnixStream) -> Option<(u32, u32)> {
    let mut c = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: 有效的 socket；c 與 len 是可寫、大小正確的緩衝區
    let rc = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut c).cast(),
            &raw mut len,
        )
    };
    (rc == 0).then(|| (c.uid, u32::try_from(c.pid).unwrap_or(0)))
}

/// 抽象命名空間的位址。
fn addr(name: &str) -> std::io::Result<SocketAddr> {
    SocketAddr::from_abstract_name(name.as_bytes())
}

/// 用戶端（測試與 Android 主 App 的播放器那一端用）：連上 `name`。
pub fn connect(name: &str) -> std::io::Result<UnixStream> {
    UnixStream::connect_addr(&addr(name)?)
}

impl Server {
    /// 開始監聽（協定的名稱，[`pipe_name`]）。
    pub fn start() -> Result<Server, Error> {
        let name = pipe_name().ok_or(Error::Os(-1))?;
        Self::start_named(&name)
    }

    /// 用指定的名稱開始監聽：測試用（不要佔用正式的名稱）。
    pub fn start_named(name: &str) -> Result<Server, Error> {
        let a = addr(name).map_err(|e| os(&e))?;
        let listener = UnixListener::bind_addr(&a).map_err(|e| match e.kind() {
            ErrorKind::AddrInUse => Error::Taken,
            _ => os(&e),
        })?;
        listener.set_nonblocking(true).map_err(|e| os(&e))?;
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            live: AtomicUsize::new(0),
            cmds: Mutex::new(HashMap::new()),
            tx: Mutex::new(tx),
        });
        let s = shared.clone();
        let handle = std::thread::Builder::new()
            .name("karastella-bridge".into())
            .spawn(move || listen(&s, &listener))
            .map_err(|e| os(&e))?;
        Ok(Server {
            shared,
            rx,
            listener: Some(handle),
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

    /// 送完已排的再關（等對方斷線，最多 1 秒）。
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
        if let Ok(m) = self.shared.cmds.lock() {
            for tx in m.values() {
                let _ = tx.send(Cmd::Disconnect);
            }
        }
        if let Some(h) = self.listener.take() {
            let _ = h.join();
        }
    }
}

fn emit(shared: &Shared, e: Incoming) {
    if let Ok(tx) = shared.tx.lock() {
        let _ = tx.send(e);
    }
}

fn listen(shared: &Arc<Shared>, listener: &UnixListener) {
    let mut conns: Vec<JoinHandle<()>> = Vec::new();
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                // 不是同一個使用者的：不等它送東西（名額只有 MAX_CONN 個），接起來就關
                if peer_cred(&stream).is_none_or(|c| c.0 != my_uid()) {
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                if shared.live.load(Ordering::SeqCst) >= MAX_CONN {
                    // 滿了：接起來馬上關（對方讀到 EOF）
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
                let (ctx, crx) = channel();
                if let Ok(mut m) = shared.cmds.lock() {
                    m.insert(id, ctx);
                }
                shared.live.fetch_add(1, Ordering::SeqCst);
                let s = shared.clone();
                if let Ok(h) = std::thread::Builder::new()
                    .name(format!("karastella-bridge-{id}"))
                    .spawn(move || {
                        serve(&s, id, stream, &crx);
                        if let Ok(mut m) = s.cmds.lock() {
                            m.remove(&id);
                        }
                        s.live.fetch_sub(1, Ordering::SeqCst);
                        emit(&s, Incoming::Gone { id });
                    })
                {
                    conns.push(h);
                } else {
                    shared.live.fetch_sub(1, Ordering::SeqCst);
                }
                conns.retain(|h| !h.is_finished());
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(SLICE_MS));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(SLICE_MS)),
        }
    }
    for h in conns {
        let _ = h.join();
    }
}

/// 一個連線：讀、切行、照指令寫或關。回來時呼叫端交出 `Gone`。
fn serve(shared: &Shared, id: u64, mut s: UnixStream, cmds: &Receiver<Cmd>) {
    let (uid, pid) = peer_cred(&s).unwrap_or((u32::MAX, 0));
    let trusted = uid == my_uid();
    emit(shared, Incoming::Connected { id, pid });
    if s.set_nonblocking(false).is_err()
        || s.set_read_timeout(Some(Duration::from_millis(SLICE_MS)))
            .is_err()
        || s.set_write_timeout(Some(Duration::from_millis(WRITE_MS)))
            .is_err()
    {
        return;
    }
    let mut line: Vec<u8> = Vec::new();
    let mut skipping = false;
    let mut buf = [0u8; 8192];
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            let _ = s.shutdown(Shutdown::Both);
            return;
        }
        // 指令：寫、送完再關、立刻斷線
        loop {
            match cmds.try_recv() {
                Ok(Cmd::Send(b)) => {
                    if s.write_all(&b).is_err() {
                        let _ = s.shutdown(Shutdown::Both);
                        return;
                    }
                }
                Ok(Cmd::Close) => {
                    let _ = s.flush();
                    let _ = s.shutdown(Shutdown::Write);
                    let until = Instant::now() + Duration::from_millis(CLOSE_MS);
                    // 等對方斷線（讀到 EOF）或期限到；中間收到的不交出
                    while Instant::now() < until {
                        match s.read(&mut buf) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    ErrorKind::WouldBlock | ErrorKind::TimedOut
                                ) => {}
                            Err(_) => break,
                        }
                    }
                    let _ = s.shutdown(Shutdown::Both);
                    return;
                }
                Ok(Cmd::Disconnect) | Err(TryRecvError::Disconnected) => {
                    let _ = s.shutdown(Shutdown::Both);
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let n = match s.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return,
        };
        for &b in &buf[..n] {
            if b == b'\n' {
                if !trusted {
                    // 不是自己這個使用者：回報一次就斷線，什麼都不交出
                    emit(shared, Incoming::WrongUser { id });
                    let _ = s.shutdown(Shutdown::Both);
                    return;
                }
                if skipping {
                    skipping = false;
                    emit(shared, Incoming::Oversized { id });
                } else {
                    emit(
                        shared,
                        Incoming::Line {
                            id,
                            data: std::mem::take(&mut line),
                        },
                    );
                }
                line.clear();
                continue;
            }
            if skipping {
                continue;
            }
            if line.len() >= MAX_LINE {
                skipping = true;
                line.clear();
                continue;
            }
            line.push(b);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn name(tag: &str) -> String {
        format!("karastella-bridge-test-{}-{tag}", std::process::id())
    }

    fn wait(server: &Server, n: usize) -> Vec<Incoming> {
        let mut out = Vec::new();
        let until = Instant::now() + Duration::from_secs(3);
        while out.len() < n && Instant::now() < until {
            out.extend(server.recv(Duration::from_millis(50)));
        }
        out
    }

    #[test]
    fn lines_come_through_and_replies_go_back() {
        let n = name("lines");
        let server = Server::start_named(&n).unwrap();
        let mut c = connect(&n).unwrap();
        c.write_all(b"{\"v\":1,\"type\":\"hello\"}\nsecond\n")
            .unwrap();
        let ev = wait(&server, 3);
        let Incoming::Connected { id, pid } = ev[0] else {
            panic!("{ev:?}")
        };
        assert_eq!(pid, std::process::id(), "SO_PEERCRED 的 pid");
        assert_eq!(
            ev[1],
            Incoming::Line {
                id,
                data: b"{\"v\":1,\"type\":\"hello\"}".to_vec()
            }
        );
        assert_eq!(
            ev[2],
            Incoming::Line {
                id,
                data: b"second".to_vec()
            }
        );
        server.send(id, b"welcome\n".to_vec());
        let mut got = [0u8; 8];
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"welcome\n");
        drop(c);
        assert_eq!(wait(&server, 1), vec![Incoming::Gone { id }]);
    }

    #[test]
    fn the_name_can_only_be_taken_once() {
        let n = name("taken");
        let _a = Server::start_named(&n).unwrap();
        assert_eq!(Server::start_named(&n).err(), Some(Error::Taken));
    }

    #[test]
    fn oversized_lines_are_dropped_to_the_next_newline() {
        let n = name("big");
        let server = Server::start_named(&n).unwrap();
        let mut c = connect(&n).unwrap();
        let mut big = vec![b'x'; MAX_LINE + 10];
        big.extend_from_slice(b"\nok\n");
        c.write_all(&big).unwrap();
        let ev = wait(&server, 3);
        let Incoming::Connected { id, .. } = ev[0] else {
            panic!("{ev:?}")
        };
        assert_eq!(ev[1], Incoming::Oversized { id });
        assert_eq!(
            ev[2],
            Incoming::Line {
                id,
                data: b"ok".to_vec()
            }
        );
    }

    #[test]
    fn close_sends_what_is_queued_then_hangs_up() {
        let n = name("close");
        let server = Server::start_named(&n).unwrap();
        let mut c = connect(&n).unwrap();
        c.write_all(b"hi\n").unwrap();
        let ev = wait(&server, 2);
        let Incoming::Connected { id, .. } = ev[0] else {
            panic!("{ev:?}")
        };
        server.send(id, b"bye\n".to_vec());
        server.close(id);
        let mut all = Vec::new();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"bye\n", "送完再關：對方讀到那一行、然後 EOF");
        drop(c);
        assert_eq!(wait(&server, 1), vec![Incoming::Gone { id }]);
    }

    #[test]
    fn disconnect_and_drop_hang_up_right_away() {
        let n = name("drop");
        let server = Server::start_named(&n).unwrap();
        let mut c = connect(&n).unwrap();
        c.write_all(b"hi\n").unwrap();
        let ev = wait(&server, 2);
        let Incoming::Connected { id, .. } = ev[0] else {
            panic!("{ev:?}")
        };
        server.disconnect(id);
        let mut all = Vec::new();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.read_to_end(&mut all).unwrap();
        assert!(all.is_empty());
        assert_eq!(wait(&server, 1), vec![Incoming::Gone { id }]);
        // 丟掉伺服器之後名稱放出來，可以再開
        drop(server);
        let _again = Server::start_named(&n).unwrap();
    }

    #[test]
    fn more_than_max_connections_are_turned_away() {
        let n = name("max");
        let server = Server::start_named(&n).unwrap();
        let mut cs: Vec<UnixStream> = (0..MAX_CONN).map(|_| connect(&n).unwrap()).collect();
        let ev = wait(&server, MAX_CONN);
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, Incoming::Connected { .. }))
                .count(),
            MAX_CONN
        );
        let mut extra = connect(&n).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut b = Vec::new();
        assert_eq!(extra.read_to_end(&mut b).unwrap(), 0, "第 9 個讀到 EOF");
        assert!(wait(&server, 1).is_empty(), "第 9 個不算連上");
        cs.clear();
    }
}
