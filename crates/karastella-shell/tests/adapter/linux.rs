//! `adapter_client` 測試的 Linux 部分：載入 gcc 編的程式庫、假伺服器的通道（抽象命名空間的 socket）、伺服器的身分。

use std::ffi::{CStr, CString, c_void};
use std::io::{ErrorKind, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::{Got, trusted};

fn library() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/adapters/client/libkarastella_bridge.so");
    assert!(
        p.is_file(),
        "找不到 {}；先執行 cargo xtask adapters client（用 gcc 編好外掛的共用用戶端）",
        p.display()
    );
    p
}

/// 用戶端匯出的函式。
pub fn symbol(name: &CStr) -> *const c_void {
    static MODULE: OnceLock<usize> = OnceLock::new();
    let m = *MODULE.get_or_init(|| {
        let path = CString::new(library().to_string_lossy().into_owned()).unwrap();
        let m = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) };
        assert!(!m.is_null(), "載入用戶端失敗");
        m as usize
    });
    let f = unsafe { libc::dlsym(m as *mut c_void, name.as_ptr()) };
    assert!(!f.is_null(), "沒有匯出 {name:?}");
    f
}

/// 每個測試自己的名稱（抽象命名空間）。
pub fn test_pipe() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "karastella-client-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )
}

/// 假伺服器的通道：一次只接一個連線（和 Windows 的單一管道實例相同，等連線的時候才聽）。
pub struct Channel {
    name: String,
    listener: Option<UnixListener>,
    conn: Option<UnixStream>,
}

impl Channel {
    /// `buffer`：Linux 用核心預設的緩衝區（約 200 KB），這個值不用。
    pub fn new(name: &str, _buffer: u32) -> Channel {
        let mut c = Channel {
            name: name.to_owned(),
            listener: None,
            conn: None,
        };
        c.listen();
        c
    }

    fn listen(&mut self) {
        if self.listener.is_none() {
            let a = SocketAddr::from_abstract_name(self.name.as_bytes()).unwrap();
            let l = UnixListener::bind_addr(&a).expect("開得了假伺服器");
            l.set_nonblocking(true).unwrap();
            self.listener = Some(l);
        }
    }

    /// 等用戶端連上（最多 ms）。
    pub fn accept(&mut self, ms: u32) -> bool {
        self.listen();
        let end = Instant::now() + Duration::from_millis(ms.into());
        loop {
            let got = self.listener.as_ref().unwrap().accept();
            match got {
                Ok((s, _)) => {
                    s.set_nonblocking(false).unwrap();
                    self.conn = Some(s);
                    self.listener = None;
                    return true;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => panic!("accept：{e}"),
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 讀一段（最多 ms）。
    pub fn read(&mut self, ms: u32) -> Got {
        let Some(s) = &mut self.conn else {
            return Got::Broken;
        };
        s.set_read_timeout(Some(Duration::from_millis(ms.max(1).into())))
            .unwrap();
        let mut buf = vec![0u8; 8192];
        match s.read(&mut buf) {
            Ok(0) => Got::Broken,
            Ok(n) => {
                buf.truncate(n);
                Got::Data(buf)
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                Got::Nothing
            }
            Err(_) => Got::Broken,
        }
    }

    pub fn write(&self, data: &[u8]) {
        self.conn.as_ref().unwrap().write_all(data).unwrap();
    }

    /// 斷掉這個連線（之後可以再 accept）。
    pub fn disconnect(&mut self) {
        self.conn = None;
        self.listener = None;
    }

    /// Unix socket 沒有模擬等級可看：伺服器只拿得到對方的 uid、pid。
    pub fn check_client_identity(&self) {}
}

#[test]
fn the_server_must_be_the_same_user() {
    assert!(trusted(std::process::id()));
    // pid 1：別的使用者（以一般使用者跑測試時）
    // SAFETY: getuid 沒有參數、不會失敗
    if unsafe { libc::getuid() } != 0 {
        assert!(!trusted(1));
    }
    // 不存在的行程
    assert!(!trusted(0x7FFF_FFF0));
}

#[test]
fn absolute_paths_of_this_system_are_sent() {
    use super::{Client, FakeServer, Track, fast, json, kind};
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    c.now_playing(&Track::simple("/home/u/音樂/a \"q\".flac"));
    let lines = s.until(3000, |l| l.iter().any(|x| kind(x) == "now_playing"));
    let np = lines.iter().find(|x| kind(x) == "now_playing").unwrap();
    assert_eq!(json(np)["path"], "/home/u/音樂/a \"q\".flac");
    drop(c);
}
