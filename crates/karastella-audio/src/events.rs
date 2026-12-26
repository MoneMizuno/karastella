//! 播放器的事件：音訊回呼裡發、主執行緒取。
//!
//! - 回呼那一端只有一個寫的人（單一生產者）：固定大小的環狀佇列，槽位是原子整數；不配置記憶體、不拿鎖。
//!   滿了就丟掉並計數（主執行緒太久沒來取時，不讓回呼等）。
//! - 輸出流的錯誤從 cpal 的錯誤回呼來（可能是另一條執行緒），不進佇列：記在一個原子欄位，主執行緒取一次就清掉。
//! - 有事件時呼叫 [`Notify`]（Windows 是設一個事件物件，畫面端用 `QWinEventNotifier` 等它），主執行緒不用輪詢。

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// 通知主執行緒「有事件」。在音訊回呼裡呼叫：不能配置記憶體、不能拿鎖、不能等。
pub trait Notify: Send + Sync {
    fn notify(&self);
}

/// 事件的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// 開始播放（播放的指令生效）
    Started,
    /// 暫停生效
    Paused,
    /// 播到曲尾而停下
    Ended,
    /// 跳轉生效
    Seeked,
    /// A-B 循環繞回
    Wrapped,
}

impl EventKind {
    fn code(self) -> u64 {
        match self {
            Self::Started => 1,
            Self::Paused => 2,
            Self::Ended => 3,
            Self::Seeked => 4,
            Self::Wrapped => 5,
        }
    }

    fn from_code(c: u64) -> Option<Self> {
        Some(match c {
            1 => Self::Started,
            2 => Self::Paused,
            3 => Self::Ended,
            4 => Self::Seeked,
            5 => Self::Wrapped,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Paused => "paused",
            Self::Ended => "ended",
            Self::Seeked => "seeked",
            Self::Wrapped => "wrapped",
        }
    }
}

/// 一個事件：種類與當時的歌曲位置（取樣序號，播放器的取樣率）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: EventKind,
    pub frame: u64,
}

/// 輸出流被外部停止的原因（diagnostics `audio.playback_stopped` 的 reason）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    DeviceRemoved,
    StreamError,
    System,
}

impl StopReason {
    fn code(self) -> u32 {
        match self {
            Self::DeviceRemoved => 1,
            Self::StreamError => 2,
            Self::System => 3,
        }
    }

    fn from_code(c: u32) -> Option<Self> {
        Some(match c {
            1 => Self::DeviceRemoved,
            2 => Self::StreamError,
            3 => Self::System,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::DeviceRemoved => "device_removed",
            Self::StreamError => "stream_error",
            Self::System => "system",
        }
    }
}

/// 佇列的大小（一次播放的事件很少；滿了只會在主執行緒卡住很久時發生）。
const CAPACITY: usize = 256;
const FRAME_BITS: u32 = 56;
const FRAME_MASK: u64 = (1 << FRAME_BITS) - 1;

pub struct Events {
    slots: Box<[AtomicU64]>,
    /// 寫到第幾個（只有回呼寫）
    head: AtomicUsize,
    /// 讀到第幾個（只有主執行緒寫）
    tail: AtomicUsize,
    dropped: AtomicU64,
    stopped: AtomicU32,
    notify: Option<Arc<dyn Notify>>,
}

impl Events {
    pub fn new(notify: Option<Arc<dyn Notify>>) -> Events {
        Events {
            slots: (0..CAPACITY).map(|_| AtomicU64::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            stopped: AtomicU32::new(0),
            notify,
        }
    }

    /// 回呼那一端：放一個事件（只能有一個呼叫的執行緒）。
    pub(crate) fn push(&self, kind: EventKind, frame: u64) {
        let h = self.head.load(Ordering::Relaxed);
        let t = self.tail.load(Ordering::Acquire);
        if h.wrapping_sub(t) >= CAPACITY {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        } else {
            let v = (kind.code() << FRAME_BITS) | (frame & FRAME_MASK);
            self.slots[h % CAPACITY].store(v, Ordering::Relaxed);
            self.head.store(h.wrapping_add(1), Ordering::Release);
        }
        self.ring();
    }

    /// 測試用：當作輸出流被外部停掉（拔不了真的裝置時驗呼叫端的處理）。
    #[doc(hidden)]
    pub fn simulate_stop(&self, reason: StopReason) {
        self.stop(reason);
    }

    /// 錯誤回呼：輸出流被外部停止（第一個原因留著，直到主執行緒取走）。
    pub(crate) fn stop(&self, reason: StopReason) {
        let _ =
            self.stopped
                .compare_exchange(0, reason.code(), Ordering::AcqRel, Ordering::Relaxed);
        self.ring();
    }

    fn ring(&self) {
        if let Some(n) = &self.notify {
            n.notify();
        }
    }

    /// 主執行緒：取出目前所有的事件（照發生的順序）。
    pub fn take(&self) -> Vec<Event> {
        let t = self.tail.load(Ordering::Relaxed);
        let h = self.head.load(Ordering::Acquire);
        let mut out = Vec::with_capacity(h.wrapping_sub(t));
        let mut i = t;
        while i != h {
            let v = self.slots[i % CAPACITY].load(Ordering::Relaxed);
            if let Some(kind) = EventKind::from_code(v >> FRAME_BITS) {
                out.push(Event {
                    kind,
                    frame: v & FRAME_MASK,
                });
            }
            i = i.wrapping_add(1);
        }
        self.tail.store(h, Ordering::Release);
        out
    }

    /// 主執行緒：輸出流被外部停止的原因（取一次就清掉）。
    pub fn take_stopped(&self) -> Option<StopReason> {
        StopReason::from_code(self.stopped.swap(0, Ordering::AcqRel))
    }

    /// 佇列滿而丟掉的事件數（累計）。
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Count(AtomicUsize);
    impl Notify for Count {
        fn notify(&self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn events_come_out_in_order_and_notify() {
        let n = Arc::new(Count(AtomicUsize::new(0)));
        let e = Events::new(Some(n.clone()));
        e.push(EventKind::Started, 10);
        e.push(EventKind::Ended, 1 << 40);
        assert_eq!(n.0.load(Ordering::Relaxed), 2);
        let got = e.take();
        assert_eq!(
            got,
            vec![
                Event {
                    kind: EventKind::Started,
                    frame: 10
                },
                Event {
                    kind: EventKind::Ended,
                    frame: 1 << 40
                }
            ]
        );
        assert!(e.take().is_empty());
    }

    #[test]
    fn full_queue_drops_instead_of_waiting() {
        let e = Events::new(None);
        for i in 0..(CAPACITY as u64 + 5) {
            e.push(EventKind::Wrapped, i);
        }
        assert_eq!(e.dropped(), 5);
        let got = e.take();
        assert_eq!(got.len(), CAPACITY);
        assert_eq!(got[0].frame, 0);
        // 取走之後又能放
        e.push(EventKind::Paused, 1);
        assert_eq!(e.take().len(), 1);
    }

    #[test]
    fn first_stop_reason_is_kept_until_taken() {
        let e = Events::new(None);
        e.stop(StopReason::DeviceRemoved);
        e.stop(StopReason::StreamError);
        assert_eq!(e.take_stopped(), Some(StopReason::DeviceRemoved));
        assert_eq!(e.take_stopped(), None);
    }

    #[test]
    fn producer_and_consumer_on_two_threads() {
        let e = Arc::new(Events::new(None));
        let p = e.clone();
        let t = std::thread::spawn(move || {
            for i in 0..10_000u64 {
                p.push(EventKind::Seeked, i);
                if i % 64 == 0 {
                    std::thread::yield_now();
                }
            }
        });
        let mut seen = Vec::new();
        while !t.is_finished() {
            seen.extend(e.take().into_iter().map(|ev| ev.frame));
        }
        t.join().unwrap();
        seen.extend(e.take().into_iter().map(|ev| ev.frame));
        // 沒丟的照順序、不重複
        assert!(seen.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(seen.len() as u64 + e.dropped(), 10_000);
    }
}
