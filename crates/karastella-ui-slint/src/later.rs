//! 在背景做、畫面最多等 0.1 秒（gui-style §5.1）：很快就好的當場拿到結果（不閃「讀取中」），還沒好的用計時器再看。
//!
//! 丟掉 [`Later`]（關對話框、換了要做的事）就請背景停下來；背景的那一輪要自己偶爾問一下。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

/// 畫面最多等這麼久。
const NOW: Duration = Duration::from_millis(100);

/// 還沒好的時候多久看一次。
pub(crate) const POLL: Duration = Duration::from_millis(50);

/// 背景的一件工作。
pub(crate) struct Later<T> {
    rx: Receiver<T>,
    stop: Arc<AtomicBool>,
}

/// 開始之後：當場就好了，或還在做。
pub(crate) enum Start<T> {
    Done(T),
    Later(Later<T>),
}

/// 給背景那一輪用的：交結果、問還要不要。
pub(crate) struct Out<T> {
    tx: Sender<T>,
    stop: Arc<AtomicBool>,
}

impl<T> Out<T> {
    /// 不要了（對話框關了、按了取消）。
    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(crate) fn send(&self, x: T) {
        let _ = self.tx.send(x);
    }
}

impl<T: Send + 'static> Later<T> {
    /// 在背景做 `work`；結果（一個或好幾個）用 [`Out::send`] 交。介面語言的字在那條執行緒照樣查得到。
    pub(crate) fn spawn(work: impl FnOnce(&Out<T>) + Send + 'static) -> Later<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let out = Out {
            tx,
            stop: stop.clone(),
        };
        let texts = crate::tr_snapshot();
        std::thread::spawn(move || {
            crate::use_tr_snapshot(texts);
            work(&out);
        });
        Later { rx, stop }
    }

    /// 只有一個結果的工作：先等 0.1 秒。`work` 停下來時回 `None`（之後 [`Later::take`] 會說沒有結果了）。
    pub(crate) fn start(work: impl FnOnce(&Out<T>) -> Option<T> + Send + 'static) -> Start<T> {
        let l = Later::spawn(move |out| {
            if let Some(r) = work(out) {
                out.send(r);
            }
        });
        match l.rx.recv_timeout(NOW) {
            Ok(r) => Start::Done(r),
            Err(_) => Start::Later(l),
        }
    }
}

impl<T> Later<T> {
    /// 目前交出來的，與還會不會有（背景做完就是 `false`）。
    pub(crate) fn drain(&self) -> (Vec<T>, bool) {
        let mut got = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(x) => got.push(x),
                Err(TryRecvError::Empty) => return (got, true),
                Err(TryRecvError::Disconnected) => return (got, false),
            }
        }
    }

    /// 只有一個結果的工作好了沒：還沒好是 `None`，好了是 `Some(Some(結果))`，停下來沒有結果是 `Some(None)`。
    pub(crate) fn take(&self) -> Option<Option<T>> {
        let (mut got, more) = self.drain();
        match got.pop() {
            Some(x) => Some(Some(x)),
            None if more => None,
            None => Some(None),
        }
    }
}

/// 在背景做 `work`，做完在畫面執行緒接著做 `then`。0.1 秒內就好的當場接著做；還沒好時先叫 `slow`（寫「正在…」）。
/// 背景沒做完就結束（不該發生）時 `then` 不會被叫到。
pub(crate) fn run_then<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    slow: impl FnOnce(),
    then: impl FnOnce(T) + 'static,
) {
    match Later::start(move |_| Some(work())) {
        Start::Done(r) => then(r),
        Start::Later(l) => {
            slow();
            follow(l, then);
        }
    }
}

fn follow<T: Send + 'static>(l: Later<T>, then: impl FnOnce(T) + 'static) {
    slint::Timer::single_shot(POLL, move || match l.take() {
        None => follow(l, then),
        Some(Some(r)) => then(r),
        Some(None) => {}
    });
}

impl<T> Drop for Later<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<T>(l: &Later<T>) -> Option<T> {
        loop {
            if let Some(r) = l.take() {
                return r;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_quick_job_is_done_at_once_and_a_slow_one_later() {
        // 測試同時跑很多個時，一次可能來不及：幾次裡有一次當場做完就算
        assert!((0..50).any(|_| matches!(Later::start(|_| Some(7)), Start::Done(7))));
        let slow = Later::start(|_| {
            std::thread::sleep(Duration::from_millis(400));
            Some(8)
        });
        let Start::Later(l) = slow else {
            panic!("0.1 秒內不會好");
        };
        assert!(l.take().is_none(), "還沒好");
        assert_eq!(wait(&l), Some(8));
    }

    #[test]
    fn dropping_it_asks_the_job_to_stop() {
        let (tx, rx) = std::sync::mpsc::channel();
        let l: Later<()> = Later::spawn(move |out| {
            while !out.stopped() {
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = tx.send("停了");
        });
        drop(l);
        assert_eq!(rx.recv_timeout(Duration::from_secs(20)), Ok("停了"));
    }

    #[test]
    fn a_job_can_send_many_results() {
        let l = Later::spawn(|out| {
            for i in 0..100 {
                out.send(i);
            }
        });
        let mut all = Vec::new();
        loop {
            let (got, more) = l.drain();
            all.extend(got);
            if !more {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(all, (0..100).collect::<Vec<_>>());
    }
}
