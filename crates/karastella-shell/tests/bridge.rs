//! player-bridge 伺服器：開一次伺服器，照順序走過所有情境（管道名稱整個工作階段只有一個，
//! 所以放在同一個測試裡）。客戶端是測試自己用的同步讀寫（不是 adapters/bridge 的正式用戶端）。
#![cfg(windows)]
#![allow(unsafe_code, clippy::unwrap_used)]

use std::time::{Duration, Instant};

use karastella_shell::bridge::{Error, Incoming, MAX_LINE, Server, pipe_name};
use windows::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, READ_CONTROL, ReadFile,
    WriteFile,
};
use windows::core::PCWSTR;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 測試專用的管道名稱（協定的名稱加上行程編號）：使用者開著桌面歌詞時，協定的名稱已經被它佔著
fn test_name() -> String {
    format!("{}-test-{}", pipe_name().unwrap(), std::process::id())
}

fn open_client() -> HANDLE {
    let n = wide(&test_name());
    unsafe {
        CreateFileW(
            PCWSTR(n.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0 | READ_CONTROL.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .unwrap()
}

fn write(h: HANDLE, data: &[u8]) {
    let mut n = 0u32;
    unsafe { WriteFile(h, Some(data), Some(&mut n), None) }.unwrap();
    assert_eq!(n as usize, data.len());
}

/// 讀到一個 `\n` 或對方斷線為止。
fn read_line(h: HANDLE) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    loop {
        let mut n = 0u32;
        if unsafe { ReadFile(h, Some(&mut b), Some(&mut n), None) }.is_err() || n == 0 {
            return if out.is_empty() { None } else { Some(out) };
        }
        if b[0] == b'\n' {
            return Some(out);
        }
        out.push(b[0]);
    }
}

/// 收事件直到 `pred` 成立（最多 5 秒）。
fn wait_for(server: &Server, seen: &mut Vec<Incoming>, pred: impl Fn(&[Incoming]) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !pred(seen) {
        assert!(Instant::now() < end, "等不到：{seen:?}");
        seen.extend(server.recv(Duration::from_millis(100)));
    }
}

fn connected_id(seen: &[Incoming], skip: usize) -> u64 {
    seen.iter()
        .filter_map(|e| {
            if let Incoming::Connected { id, .. } = e {
                Some(*id)
            } else {
                None
            }
        })
        .nth(skip)
        .unwrap()
}

#[test]
fn bridge_server_end_to_end() {
    let server = Server::start_named(&test_name()).expect("開伺服器");
    // 名稱已經有人用：第二個開不起來
    assert_eq!(Server::start_named(&test_name()).err(), Some(Error::Taken));
    let mut seen = Vec::new();

    // ① 連上、一行一則、回覆讀得到；pid 是自己
    let c = open_client();
    write(
        c,
        b"{\"v\":1,\"type\":\"hello\",\"player\":\"test\"}\n{\"v\":1,\"type\":\"ping\"}\n",
    );
    wait_for(&server, &mut seen, |s| {
        s.iter()
            .filter(|e| matches!(e, Incoming::Line { .. }))
            .count()
            == 2
    });
    let id = connected_id(&seen, 0);
    assert!(
        seen.iter()
            .any(|e| matches!(e, Incoming::Connected { pid, .. } if *pid == std::process::id()))
    );
    let lines: Vec<&Vec<u8>> = seen
        .iter()
        .filter_map(|e| {
            if let Incoming::Line { data, .. } = e {
                Some(data)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        lines[0].as_slice(),
        br#"{"v":1,"type":"hello","player":"test"}"#
    );
    server.send(
        id,
        b"{\"v\":1,\"type\":\"welcome\",\"accepted\":true}\n".to_vec(),
    );
    assert_eq!(
        read_line(c).unwrap(),
        br#"{"v":1,"type":"welcome","accepted":true}"#
    );

    // ② DACL 只有自己這個使用者（讀回管道的安全描述元）
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let r = GetSecurityInfo(
            c,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        );
        assert!(r.is_ok(), "{r:?}");
        let mut s = windows::core::PWSTR::null();
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut s,
            None,
        )
        .unwrap();
        let sddl = s.to_string().unwrap();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        let name = pipe_name().unwrap();
        let sid = name
            .split('-')
            .skip(2)
            .take_while(|p| !p.chars().all(|c| c.is_ascii_digit()) || p.len() > 3)
            .collect::<Vec<_>>()
            .join("-");
        assert!(sddl.starts_with("D:P"), "{sddl}");
        assert_eq!(sddl.matches("(A;").count(), 1, "只有一條允許：{sddl}");
        assert!(sddl.contains(&sid), "{sddl} 沒有 {sid}");
    }

    // ③ 超長的一行：報 Oversized、丟到下一個 \n，之後照常
    seen.clear();
    let mut big = vec![b'x'; MAX_LINE + 10];
    big.push(b'\n');
    write(c, &big);
    write(c, b"{\"v\":1,\"type\":\"ping\"}\n");
    wait_for(&server, &mut seen, |s| {
        s.iter().any(|e| matches!(e, Incoming::Line { .. }))
    });
    assert!(seen.iter().any(|e| matches!(e, Incoming::Oversized { .. })));
    assert_eq!(
        seen.iter()
            .filter(|e| matches!(e, Incoming::Line { .. }))
            .count(),
        1
    );

    // ④ 送完再關：對方先讀到回覆，再看到斷線
    server.send(
        id,
        b"{\"v\":1,\"type\":\"welcome\",\"accepted\":false,\"reason\":\"version\"}\n".to_vec(),
    );
    server.close(id);
    assert!(read_line(c).unwrap().ends_with(br#""reason":"version"}"#));
    unsafe {
        let _ = CloseHandle(c);
    }
    seen.clear();
    wait_for(&server, &mut seen, |s| {
        s.iter()
            .any(|e| matches!(e, Incoming::Gone { id: g } if *g == id))
    });

    // ⑤ 立刻斷線
    let c2 = open_client();
    seen.clear();
    wait_for(&server, &mut seen, |s| {
        s.iter().any(|e| matches!(e, Incoming::Connected { .. }))
    });
    let id2 = connected_id(&seen, 0);
    server.disconnect(id2);
    wait_for(&server, &mut seen, |s| {
        s.iter()
            .any(|e| matches!(e, Incoming::Gone { id: g } if *g == id2))
    });
    assert_eq!(read_line(c2), None);
    unsafe {
        let _ = CloseHandle(c2);
    }
    drop(server);
    // 關掉之後可以再開（名稱釋放了）
    let again = Server::start_named(&test_name()).expect("再開");
    drop(again);
}
