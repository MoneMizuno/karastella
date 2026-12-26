//! 全域熱鍵（design/lyrics-ui §3.5）：Windows 的 `RegisterHotKey`。
//!
//! - 一條專用的執行緒跑訊息迴圈：`RegisterHotKey(NULL, …)` 的 `WM_HOTKEY` 送到註冊它的執行緒，`UnregisterHotKey`
//!   也要在同一條執行緒上做，所以註冊與取消都經 `PostThreadMessageW` 交給它、結果用 channel 回來（最多等 2 秒）。
//! - 按下時把 id 排進佇列並設事件（[`Hotkeys::event_handle`]；畫面端用 `QWinEventNotifier` 等它，主執行緒不輪詢）。
//! - 按鍵字串照 Qt 的 PortableText（`"Ctrl+Alt+L"`、`"Shift+F9"`）。認得的鍵：A～Z、0～9、F1～F24、方向鍵、
//!   Home、End、PgUp、PgDown、Ins、Del、Space；至少要一個修飾鍵（F1～F24 除外）——其他一律 [`Outcome::Invalid`]，
//!   不靠猜（暫定，PV-87）。註冊時一律加 `MOD_NOREPEAT`（按住不重複觸發）。
//! - 不送任何輸入給別的程式；測試用 [`Hotkeys::simulate`] 直接把 `WM_HOTKEY` 投到自己的執行緒。

#![allow(unsafe_code)]

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY, WM_QUIT,
};

use crate::ShellError;
use crate::event::OsEvent;

/// 註冊的結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    /// 被其他程式（或這個程式的另一個熱鍵）佔用。
    Taken,
    /// 這個按鍵字串不認得，或沒有修飾鍵。
    Invalid,
    /// 作業系統拒絕（錯誤碼）。
    Failed(u32),
}

/// 照 Qt 的 PortableText 解析：（修飾鍵, 虛擬鍵碼）。
#[must_use]
pub fn parse(text: &str) -> Option<(u32, u32)> {
    let text = text.trim();
    if text.is_empty() || text.contains(',') || text.len() > 64 {
        return None;
    }
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let (key, mods) = parts.split_last()?;
    let mut m = 0u32;
    for p in mods {
        let bit = match p.to_ascii_lowercase().as_str() {
            "ctrl" => MOD_CONTROL.0,
            "alt" => MOD_ALT.0,
            "shift" => MOD_SHIFT.0,
            "meta" => MOD_WIN.0,
            _ => return None,
        };
        if m & bit != 0 {
            return None;
        }
        m |= bit;
    }
    let k = key.to_ascii_uppercase();
    let vk = match k.as_str() {
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => u32::from(s.as_bytes()[0]),
        "SPACE" => 0x20,
        "PGUP" => 0x21,
        "PGDOWN" => 0x22,
        "END" => 0x23,
        "HOME" => 0x24,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "INS" => 0x2D,
        "DEL" => 0x2E,
        s if s.starts_with('F') && s.len() <= 3 => {
            let n: u32 = s[1..].parse().ok()?;
            if !(1..=24).contains(&n) {
                return None;
            }
            0x70 + n - 1
        }
        _ => return None,
    };
    // 沒有修飾鍵只收 F1～F24（單一個字母當熱鍵會吃掉別的程式的打字）
    if m == 0 && !(0x70..=0x87).contains(&vk) {
        return None;
    }
    Some((m, vk))
}

enum Op {
    Register(i32, u32, u32, Sender<Outcome>),
    Unregister(i32, Sender<()>),
    Simulate(i32),
}

/// 全域熱鍵的執行緒。
pub struct Hotkeys {
    thread_id: u32,
    ops: Sender<Op>,
    queue: Arc<Mutex<Vec<i32>>>,
    event: Arc<OsEvent>,
    join: Option<JoinHandle<()>>,
}

const WAIT: Duration = Duration::from_secs(2);

impl Hotkeys {
    pub fn start() -> Result<Hotkeys, ShellError> {
        let event = Arc::new(OsEvent::new()?);
        let queue = Arc::new(Mutex::new(Vec::new()));
        let (ops_tx, ops_rx) = channel::<Op>();
        let (ready_tx, ready_rx) = channel::<u32>();
        let (q, e) = (Arc::clone(&queue), Arc::clone(&event));
        let join = std::thread::Builder::new()
            .name("kotonoha-hotkeys".into())
            .spawn(move || run(&ops_rx, &ready_tx, &q, &e))
            .map_err(|_| ShellError::Os(0))?;
        let thread_id = ready_rx.recv_timeout(WAIT).map_err(|_| ShellError::Os(0))?;
        Ok(Hotkeys {
            thread_id,
            ops: ops_tx,
            queue,
            event,
            join: Some(join),
        })
    }

    fn post(&self, op: Op) -> bool {
        if self.ops.send(op).is_err() {
            return false;
        }
        // SAFETY: 投給自己開的執行緒；它已經建好訊息佇列（start 等它回報）
        unsafe { PostThreadMessageW(self.thread_id, WM_APP, WPARAM(0), LPARAM(0)) }.is_ok()
    }

    /// 註冊（同一個 id 已經有的先取消）。
    pub fn register(&self, id: i32, text: &str) -> Outcome {
        let Some((mods, vk)) = parse(text) else {
            return Outcome::Invalid;
        };
        let (tx, rx) = channel();
        if !self.post(Op::Register(id, mods, vk, tx)) {
            return Outcome::Failed(0);
        }
        rx.recv_timeout(WAIT).unwrap_or(Outcome::Failed(0))
    }

    pub fn unregister(&self, id: i32) {
        let (tx, rx) = channel();
        if self.post(Op::Unregister(id, tx)) {
            let _ = rx.recv_timeout(WAIT);
        }
    }

    /// 測試用：當作按下了 id 那個熱鍵（投 `WM_HOTKEY` 給自己的執行緒；不送任何輸入給別的程式）。
    pub fn simulate(&self, id: i32) {
        let _ = self.post(Op::Simulate(id));
    }

    /// 取出按過的熱鍵（依序）。
    pub fn take(&self) -> Vec<i32> {
        std::mem::take(
            &mut *self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    pub fn event_handle(&self) -> isize {
        self.event.handle()
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        // SAFETY: 叫自己的執行緒結束（它會先取消全部的熱鍵）
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run(ops: &Receiver<Op>, ready: &Sender<u32>, queue: &Mutex<Vec<i32>>, event: &OsEvent) {
    let mut msg = MSG::default();
    // SAFETY: 先建好這條執行緒的訊息佇列，之後 PostThreadMessageW 才送得到
    unsafe {
        let _ = PeekMessageW(&raw mut msg, None, 0, 0, PM_NOREMOVE);
    }
    // SAFETY: 僅讀取這條執行緒的 id
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut mine: HashSet<i32> = HashSet::new();
    loop {
        // SAFETY: msg 是這裡的變數；GetMessageW 回 0＝WM_QUIT、-1＝錯誤
        let r = unsafe { GetMessageW(&raw mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        if msg.message == WM_HOTKEY {
            let id = i32::try_from(msg.wParam.0).unwrap_or(-1);
            if mine.contains(&id) {
                queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(id);
                event.set();
            }
        } else if msg.message == WM_APP {
            while let Ok(op) = ops.try_recv() {
                match op {
                    Op::Register(id, mods, vk, reply) => {
                        if mine.remove(&id) {
                            // SAFETY: 這條執行緒註冊的
                            let _ = unsafe { UnregisterHotKey(None, id) };
                        }
                        // SAFETY: hwnd＝NULL：WM_HOTKEY 送到這條執行緒
                        let ok = unsafe {
                            RegisterHotKey(None, id, HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT.0), vk)
                        };
                        let out = if ok.is_ok() {
                            mine.insert(id);
                            Outcome::Ok
                        } else {
                            // SAFETY: 讀這條執行緒的最後錯誤
                            let code = unsafe { GetLastError() };
                            if code == ERROR_HOTKEY_ALREADY_REGISTERED {
                                Outcome::Taken
                            } else {
                                Outcome::Failed(code.0)
                            }
                        };
                        let _ = reply.send(out);
                    }
                    Op::Unregister(id, reply) => {
                        if mine.remove(&id) {
                            // SAFETY: 這條執行緒註冊的
                            let _ = unsafe { UnregisterHotKey(None, id) };
                        }
                        let _ = reply.send(());
                    }
                    Op::Simulate(id) => {
                        if mine.contains(&id) {
                            queue
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .push(id);
                            event.set();
                        }
                    }
                }
            }
        }
    }
    for id in mine {
        // SAFETY: 這條執行緒註冊的
        let _ = unsafe { UnregisterHotKey(None, id) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_portable_text() {
        assert_eq!(
            parse("Ctrl+Alt+L"),
            Some((MOD_CONTROL.0 | MOD_ALT.0, u32::from(b'L')))
        );
        assert_eq!(parse("shift+f9"), Some((MOD_SHIFT.0, 0x78)));
        assert_eq!(parse("F24"), Some((0, 0x87)));
        assert_eq!(
            parse("Meta+Ctrl+PgUp"),
            Some((MOD_WIN.0 | MOD_CONTROL.0, 0x21))
        );
        assert_eq!(parse("Ctrl+1"), Some((MOD_CONTROL.0, u32::from(b'1'))));
        for bad in [
            "",
            "L",
            "Ctrl+",
            "Ctrl+Ctrl+L",
            "Hyper+L",
            "Ctrl+F25",
            "Ctrl+F0",
            "Ctrl+L, Ctrl+K",
            "Ctrl+;",
            "Ctrl+Esc",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    fn wait_for(h: &Hotkeys) -> Vec<i32> {
        for _ in 0..200 {
            let got = h.take();
            if !got.is_empty() {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Vec::new()
    }

    #[test]
    fn registers_reports_taken_and_delivers_presses() {
        let h = Hotkeys::start().expect("start");
        // 很少有人用的組合（Ctrl+Alt+Shift+F23、F22）
        assert_eq!(h.register(1, "Ctrl+Alt+Shift+F23"), Outcome::Ok);
        // 同一個組合第二次註冊：被佔用
        assert_eq!(h.register(2, "Ctrl+Alt+Shift+F23"), Outcome::Taken);
        assert_eq!(h.register(3, "nonsense"), Outcome::Invalid);
        h.simulate(1);
        assert_eq!(wait_for(&h), vec![1]);
        // 沒註冊成功的 id 不會觸發
        h.simulate(2);
        std::thread::sleep(Duration::from_millis(50));
        assert!(h.take().is_empty());
        // 換鍵：同一個 id 重新註冊，舊的放掉（別的 id 就能用它了）
        assert_eq!(h.register(1, "Ctrl+Alt+Shift+F22"), Outcome::Ok);
        assert_eq!(h.register(2, "Ctrl+Alt+Shift+F23"), Outcome::Ok);
        h.unregister(2);
        assert_eq!(h.register(4, "Ctrl+Alt+Shift+F23"), Outcome::Ok);
        drop(h);
        // 結束時全部放掉：新的執行緒拿得到同一個組合
        let h2 = Hotkeys::start().expect("start");
        assert_eq!(h2.register(1, "Ctrl+Alt+Shift+F22"), Outcome::Ok);
        assert_eq!(h2.register(2, "Ctrl+Alt+Shift+F23"), Outcome::Ok);
    }
}
