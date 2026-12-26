//! 播放器的位置 → 畫面怎麼對時（plugin-ipc §3）。只做算術，時間一律是單調時鐘的毫秒
//! （`karastella_shell::mono_ms`、播放器外掛的 `mono_clock_ms` 同一個時鐘）。
//!
//! Qt 版 `apps/karastella_lyrics/follow.py` 的 Rust 版，規則與數字相同（PV-76），測試照搬：
//!
//! - 開始、跳轉、換曲後：第二則位置到之前停在跳轉的目標（或 0），不往前推（SP8：第一段位置會先停一下）。
//! - 播放中 1 秒沒有新位置：停在最後推算的位置、顯示成暫停，等新位置再追。
//! - 新位置和畫面的估計差不到 50 ms：不重排；記下誤差，下一次自然重排（換頁）時把速率設成 1＋誤差÷到再下一次重排的時間
//!   （上限 ±3%），再下一次回到 1.0。
//! - 畫面落後 50 ms 以上：重排往前跳。超前 50 ms～1 秒：停住，等實際位置追上再走（不倒退）。超前 1 秒以上：當作跳轉，重排往回。
//! - 播放器變速：位置帶了選填的 `rate`（例：VLC 調了播放速度）時，兩則位置之間照它推算、
//!   畫面也照它的速度走；速率變了馬上重排（[`Why::Rate`]）。沒給＝照上一次的（一開始 1.0）；換曲、停止時回到 1.0。
//!   0.1～10 以外的值不採用。

/// 播放中多久沒有位置就停住（毫秒；PV-76）。
pub const STALL_MS: f64 = 1000.0;
/// 小於這個差不重排（毫秒；PV-76）。
pub const SMALL_MS: f64 = 50.0;
/// 畫面超前超過這個就當作跳轉（毫秒；PV-76）。
pub const AHEAD_SEEK_MS: f64 = 1000.0;
/// 修誤差的速率上限（±；PV-76）。
pub const MAX_RATE_DELTA: f64 = 0.03;
/// 播放器的速率採用的範圍（Qt 版 `RATE_RANGE`）。
pub const RATE_RANGE: (f64, f64) = (0.1, 10.0);
/// 速率差不到這個不算變了（Qt 版 `RATE_EPS`）。
pub const RATE_EPS: f64 = 0.001;

/// 播放器的狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stop,
    Play,
    Pause,
}

/// 為什麼對時（記錄與測試用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Start,
    Hold,
    Resume,
    Jump,
    Wait,
    Seek,
    Stall,
    Pause,
    Stop,
    /// 播放器的速率變了
    Rate,
}

/// 請畫面從 `pos`（歌曲的時間）開始；`playing`＝照時間走；`rate`＝速率；`at`＝`pos` 是哪一刻的值（渲染端照它補建頁花的時間）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sync {
    pub pos: f64,
    pub playing: bool,
    pub rate: f64,
    pub why: Why,
    pub at: f64,
}

/// 畫面目前的樣子：從 `pos` 在 `mono` 這一刻起照 `rate` 走（`playing` 時）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub pos: f64,
    pub mono: f64,
    pub rate: f64,
    pub playing: bool,
}

/// 決定什麼時候要重新對時。回傳 `Some(Sync)`＝呼叫端照它對時；`None`＝不用動。
#[derive(Clone, Debug)]
pub struct Follower {
    pub state: State,
    /// 最近一則位置：(歌曲的毫秒, 那一刻的 mono)
    report: Option<(f64, f64)>,
    /// 開始、跳轉、換曲後等第二則位置；`hold`＝那段期間停在哪裡
    awaiting: bool,
    hold: f64,
    since: u32,
    /// 畫面目前的樣子；None＝還沒對時過
    pub shown: Option<Shown>,
    /// 超前時停住、等追上的位置
    wait_at: Option<f64>,
    stalled: bool,
    /// 下一次自然重排要修的誤差（毫秒，正＝畫面落後）
    pub error: f64,
    /// 播放器的速率（位置帶的 rate；沒給過＝1.0）
    pub play_rate: f64,
}

impl Default for Follower {
    fn default() -> Self {
        Self::new()
    }
}

impl Follower {
    pub fn new() -> Self {
        Self {
            state: State::Stop,
            report: None,
            awaiting: true,
            hold: 0.0,
            since: 0,
            shown: None,
            wait_at: None,
            stalled: false,
            error: 0.0,
            play_rate: 1.0,
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    // ── 畫面目前在哪裡

    /// 畫面此刻顯示的位置（照最後一次對時往前推）。
    pub fn displayed(&self, now: f64) -> f64 {
        match self.shown {
            None => self.hold,
            Some(s) if s.playing => s.pos + (now - s.mono) * s.rate,
            Some(s) => s.pos,
        }
    }

    /// 照最近一則位置推算的實際位置；還沒有位置時是 None。
    pub fn actual(&self, now: f64) -> Option<f64> {
        let (pos, mono) = self.report?;
        Some(if self.state == State::Play {
            pos + (now - mono) * self.play_rate
        } else {
            pos
        })
    }

    fn apply(&mut self, pos: f64, playing: bool, rate: f64, why: Why, now: f64) -> Sync {
        // 照時間走的對時一律用播放器的速率（Qt 版 `_apply`）
        let rate = if playing && rate == 1.0 && self.play_rate != 1.0 {
            self.play_rate
        } else {
            rate
        };
        self.shown = Some(Shown {
            pos,
            mono: now,
            rate,
            playing,
        });
        Sync {
            pos,
            playing,
            rate,
            why,
            at: now,
        }
    }

    // ── 播放器的事件

    /// 換曲：一切重來（本首微調由呼叫端管）。
    pub fn track(&mut self, now: f64) -> Sync {
        let state = self.state;
        self.reset();
        self.state = state;
        self.apply(0.0, false, 1.0, Why::Hold, now)
    }

    pub fn set_state(&mut self, state: State, now: f64) -> Option<Sync> {
        if state == self.state {
            return None;
        }
        if self.report.is_some() {
            // 位置的錨點移到這一刻：從播放變成暫停時推到這一刻（位置就停在這裡）；從暫停變成播放時從這一刻起算
            self.report = self.actual(now).map(|p| (p, now));
        }
        self.state = state;
        self.wait_at = None;
        self.stalled = false;
        Some(match state {
            State::Play if self.awaiting => self.apply(self.hold, false, 1.0, Why::Hold, now),
            State::Play => {
                let pos = self.actual(now).unwrap_or(self.hold);
                self.apply(pos, true, 1.0, Why::Start, now)
            }
            State::Stop => {
                self.awaiting = true;
                self.hold = 0.0;
                self.since = 0;
                self.play_rate = 1.0;
                self.apply(0.0, false, 1.0, Why::Stop, now)
            }
            State::Pause => {
                let pos = self.displayed(now);
                self.apply(pos, false, 1.0, Why::Pause, now)
            }
        })
    }

    pub fn seek(&mut self, pos: f64, now: f64) -> Sync {
        self.awaiting = true;
        self.hold = pos.max(0.0);
        self.since = 0;
        self.report = Some((self.hold, now));
        self.wait_at = None;
        self.stalled = false;
        self.error = 0.0;
        self.apply(self.hold, false, 1.0, Why::Seek, now)
    }

    /// 一則位置（`mono`＝它的時刻，外掛的 mono_clock_ms）；沒有帶速率。
    pub fn position(&mut self, pos: f64, mono: f64, now: f64) -> Option<Sync> {
        self.position_rate(pos, mono, now, None)
    }

    /// 一則位置，帶播放器的速率（選填）。
    pub fn position_rate(
        &mut self,
        pos: f64,
        mono: f64,
        now: f64,
        rate: Option<f64>,
    ) -> Option<Sync> {
        self.report = Some((pos, mono));
        self.since += 1;
        let mut changed = false;
        if let Some(r) = rate.filter(|r| (RATE_RANGE.0..=RATE_RANGE.1).contains(r)) {
            changed = (r - self.play_rate).abs() > RATE_EPS;
            if changed {
                self.play_rate = r;
            }
        }
        if self.state != State::Play {
            return None;
        }
        if changed && !self.awaiting {
            // 速率變了：照新的速度重排（不等誤差累積到 50 ms）
            self.stalled = false;
            self.wait_at = None;
            self.error = 0.0;
            let e = self.actual(now)?;
            return Some(self.apply(e, true, self.play_rate, Why::Rate, now));
        }
        if self.awaiting {
            if self.since < 2 {
                return None;
            }
            self.awaiting = false;
            let e = self.actual(now)?;
            return Some(self.apply(e, true, 1.0, Why::Resume, now));
        }
        if self.stalled {
            self.stalled = false;
            let e = self.actual(now)?;
            return Some(self.apply(e, true, 1.0, Why::Resume, now));
        }
        self.compare(now)
    }

    fn compare(&mut self, now: f64) -> Option<Sync> {
        let e = self.actual(now)?;
        if let Some(w) = self.wait_at {
            if e >= w {
                self.wait_at = None;
                return Some(self.apply(e, true, 1.0, Why::Resume, now));
            }
            return None;
        }
        let d = self.displayed(now);
        let diff = e - d;
        if diff >= SMALL_MS {
            self.error = 0.0;
            return Some(self.apply(e, true, 1.0, Why::Jump, now));
        }
        if diff <= -AHEAD_SEEK_MS {
            self.error = 0.0;
            return Some(self.apply(e, true, 1.0, Why::Seek, now));
        }
        if diff <= -SMALL_MS {
            self.wait_at = Some(d);
            return Some(self.apply(d, false, 1.0, Why::Wait, now));
        }
        self.error = diff;
        None
    }

    /// 定時呼叫（例：每 100 ms）：播放中太久沒有位置就停住；超前停住的追上了就走。
    pub fn tick(&mut self, now: f64) -> Option<Sync> {
        let (_, mono) = self.report?;
        if self.state != State::Play || self.awaiting {
            return None;
        }
        if let Some(w) = self.wait_at {
            let e = self.actual(now)?;
            if e >= w {
                self.wait_at = None;
                return Some(self.apply(e, true, 1.0, Why::Resume, now));
            }
            return None;
        }
        if !self.stalled && now - mono > STALL_MS {
            self.stalled = true;
            let d = self.displayed(now);
            return Some(self.apply(d, false, 1.0, Why::Stall, now));
        }
        None
    }

    /// 自然重排（換頁）時：這一段的速率。`span_ms`：到再下一次重排的時間（歌曲的時間）。
    /// 有記下的小誤差就修在這一段（上限 ±3%），之後回到 1.0；畫面在播的樣子跟著更新。
    pub fn next_rate(&mut self, now: f64, span_ms: f64) -> f64 {
        if !self.shown.is_some_and(|s| s.playing) {
            return self.play_rate;
        }
        let mut rate = self.play_rate;
        if self.error != 0.0 && span_ms > 0.0 {
            rate = self.play_rate
                * (1.0 + (self.error / span_ms).clamp(-MAX_RATE_DELTA, MAX_RATE_DELTA));
        }
        self.error = 0.0;
        let d = self.displayed(now);
        self.shown = Some(Shown {
            pos: d,
            mono: now,
            rate,
            playing: true,
        });
        rate
    }
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_lyrics_follow.py`（同樣的時間、同樣的期望）。
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// 換曲、播放、兩則位置之後（開始在播）。
    fn started(at: f64) -> Follower {
        let mut f = Follower::new();
        f.track(at);
        f.set_state(State::Play, at);
        f.position(0.0, at, at);
        let s = f
            .position(100.0, at + 100.0, at + 100.0)
            .expect("第二則位置要對時");
        assert!(s.playing && s.why == Why::Resume);
        f
    }

    #[test]
    fn holds_until_the_second_position_after_start_and_seek() {
        let mut f = Follower::new();
        let s = f.track(0.0);
        assert!(close(s.pos, 0.0) && !s.playing);
        let s = f.set_state(State::Play, 10.0).expect("播放");
        assert!(close(s.pos, 0.0) && !s.playing && s.why == Why::Hold);
        // 第一則位置：還停著
        assert!(f.position(0.0, 20.0, 20.0).is_none());
        assert!(close(f.displayed(200.0), 0.0));
        let s = f.position(150.0, 170.0, 175.0).expect("第二則");
        assert!(s.playing && close(s.pos, 155.0));
        // 跳轉：停在目標，第二則位置才走
        let s = f.seek(30_000.0, 1000.0);
        assert!(close(s.pos, 30_000.0) && !s.playing);
        assert!(f.position(30_000.0, 1010.0, 1010.0).is_none());
        let s = f.position(30_100.0, 1110.0, 1120.0).expect("第二則");
        assert!(close(s.pos, 30_110.0));
    }

    #[test]
    fn player_rate_moves_the_estimate_and_resyncs_when_it_changes() {
        // Z-9 A（Qt 版 test_lyrics_follow.py 的變速兩項）：速率 1.5 時兩則位置之間照 1.5 推算；變了馬上重排（why＝rate）；
        // 沒給＝照上一次的；停止時回到 1.0；範圍外的不採用
        let mut f = Follower::new();
        f.set_state(State::Play, 0.0);
        f.position(0.0, 0.0, 0.0);
        f.position(100.0, 100.0, 100.0);
        let s = f
            .position_rate(200.0, 200.0, 200.0, Some(1.5))
            .expect("速率變了要重排");
        assert_eq!(s.why, Why::Rate);
        assert!(close(s.rate, 1.5));
        assert!(close(f.actual(400.0).expect("有位置"), 200.0 + 200.0 * 1.5));
        assert!(close(f.displayed(400.0), 200.0 + 200.0 * 1.5));
        assert!(
            f.position_rate(500.0, 400.0, 400.0, None).is_none(),
            "沒給照上一次的、沒變不重排"
        );
        assert!(close(f.play_rate, 1.5));
        assert!(
            f.position_rate(650.0, 500.0, 500.0, Some(20.0)).is_none(),
            "範圍外的不採用"
        );
        assert!(close(f.play_rate, 1.5));
        f.set_state(State::Stop, 600.0);
        assert!(close(f.play_rate, 1.0));
    }

    #[test]
    fn small_error_is_corrected_by_the_rate_at_the_next_resync() {
        let mut f = started(0.0);
        // 實際比畫面快 30 ms（差不到 50 ms）：不重排
        assert!(f.position(1130.0, 1100.0, 1100.0).is_none());
        assert!(close(f.error, 30.0));
        // 換頁時：這一段（2 秒）修掉 30 ms
        assert!(close(f.next_rate(1200.0, 2000.0), 1.0 + 30.0 / 2000.0));
        // 再下一次回到 1.0
        assert!(close(f.next_rate(1300.0, 2000.0), 1.0));
        // 很大的誤差也只修 ±3%
        f.error = 10_000.0;
        assert!(close(f.next_rate(1400.0, 1000.0), 1.0 + MAX_RATE_DELTA));
    }

    #[test]
    fn behind_jumps_ahead_waits_far_ahead_seeks() {
        // 畫面落後 50 ms 以上：往前跳
        let mut f = started(0.0);
        let s = f
            .position(1000.0 + SMALL_MS + 20.0, 1000.0, 1000.0)
            .expect("跳");
        assert!(s.why == Why::Jump && s.playing && close(s.pos, 1070.0));
        // 畫面超前 50 ms～1 秒：停住等（不倒退），追上了才走
        let mut f = started(0.0);
        let s = f.position(800.0, 1000.0, 1000.0).expect("等");
        assert!(s.why == Why::Wait && !s.playing && close(s.pos, 1000.0));
        assert!(f.position(900.0, 1100.0, 1100.0).is_none());
        assert!(f.tick(1150.0).is_none());
        let s = f.tick(1210.0).expect("追上");
        assert!(s.why == Why::Resume && s.pos >= 1000.0);
        // 超前 1 秒以上：當作跳轉，往回
        let mut f = started(0.0);
        let s = f
            .position(1000.0 - AHEAD_SEEK_MS - 10.0, 1000.0, 1000.0)
            .expect("往回");
        assert!(s.why == Why::Seek && s.playing && close(s.pos, -10.0));
    }

    #[test]
    fn stall_holds_and_the_next_position_resumes() {
        let mut f = started(0.0);
        assert!(f.tick(100.0 + STALL_MS - 10.0).is_none());
        let s = f.tick(100.0 + STALL_MS + 10.0).expect("停住");
        assert!(s.why == Why::Stall && !s.playing);
        let held = s.pos;
        // 停住之後畫面不動
        assert!(close(f.displayed(5000.0), held));
        let s = f.position(4000.0, 4000.0, 4000.0).expect("續");
        assert!(s.why == Why::Resume && s.playing && close(s.pos, 4000.0));
    }

    #[test]
    fn pause_freezes_and_play_continues() {
        let mut f = started(0.0);
        let s = f.set_state(State::Pause, 600.0).expect("暫停");
        assert!(s.why == Why::Pause && !s.playing && close(s.pos, 600.0));
        assert!(close(f.displayed(5000.0), 600.0));
        // 續播從暫停的地方走
        let s = f.set_state(State::Play, 5000.0).expect("續播");
        assert!(s.playing && close(s.pos, 600.0));
        // 停止：回到 0、等新的開始
        let s = f.set_state(State::Stop, 6000.0).expect("停止");
        assert!(close(s.pos, 0.0) && !s.playing && s.why == Why::Stop);
        assert_eq!(
            f.set_state(State::Play, 6100.0).map(|s| s.why),
            Some(Why::Hold)
        );
    }

    #[test]
    fn positions_while_paused_do_not_resync() {
        let mut f = started(0.0);
        f.set_state(State::Pause, 600.0);
        assert!(f.position(600.0, 700.0, 700.0).is_none());
        assert!(f.tick(5000.0).is_none());
    }
}
