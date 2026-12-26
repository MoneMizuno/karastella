//! 音訊時鐘（tech-stack §2）：「某個時刻實際聽到的是歌曲的哪個位置」。
//!
//! 播放的回呼每一批記一筆錨點：這一批第一個取樣預計送到裝置播放的時刻、它是歌曲的第幾個取樣、
//! 播放速率、是否在播。查詢時找時刻不晚於查詢時刻的最後一筆錨點往後推算。錨點保留最近幾秒，
//! 所以跳轉、繞回、停止之後遲到的按鍵也查得到當時的位置。
//!
//! 時間一律是「時鐘奈秒」：cpal 的 `StreamInstant` 換成奈秒。WASAPI 上它就是
//! `QueryPerformanceCounter`，播放流、錄音流與 `std::time::Instant` 都是同一個計數器。

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 一批輸出的起點。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// 這一批第一個取樣預計送到裝置播放的時刻（時鐘奈秒）。
    pub at_ns: u64,
    /// 那個取樣是歌曲的第幾個取樣（以歌曲的取樣率計；變速時不是整數）。
    pub frame: f64,
    /// 播放速率（1.0 是原速）。
    pub rate: f64,
    /// 是否在播；暫停時 `frame` 就是播放頭。
    pub playing: bool,
}

/// 某個時刻聽到的位置。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub frame: f64,
    pub playing: bool,
    /// 那時的播放速率。
    pub rate: f64,
}

/// 一下打點聽到的是什麼（[`Clock::tap_heard`]）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapHeard {
    /// 歌曲的取樣位置；還沒有錨點時 None
    pub frame: Option<f64>,
    /// 算「打點中」：播放中，或停止後的寬限時間內（蓋完前進；tap-flow §2.2）
    pub live: bool,
    /// 畫面還有一個跳轉（含 A-B 繞回）在等寬限時間，而這一下聽到的已經是跳轉後的位置（tap-flow §2.4）
    pub jumped: bool,
}

/// 錨點的紀錄；播放的回呼寫、按鍵的執行緒讀。鎖只在推算的幾個運算期間持有。
pub struct Clock {
    sample_rate: u32,
    keep_ns: u64,
    anchors: Mutex<VecDeque<Anchor>>,
    /// 最近一次跳轉（含 A-B 繞回）開始聽到的時刻（時鐘奈秒；0＝還沒有）
    jump_ns: AtomicU64,
}

impl Clock {
    /// `keep`：錨點保留多久（遲到的按鍵最多查得到多久以前）。
    pub fn new(sample_rate: u32, keep: Duration) -> Self {
        Self {
            sample_rate,
            keep_ns: u64::try_from(keep.as_nanos()).unwrap_or(u64::MAX),
            anchors: Mutex::new(VecDeque::new()),
            jump_ns: AtomicU64::new(0),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 記一筆錨點；比最新一筆早超過保留時間的丟掉。時刻倒退的錨點（不該發生）也照收，查詢時以順序為準。
    pub fn push(&self, anchor: Anchor) {
        let mut a = self.lock();
        a.push_back(anchor);
        let newest = anchor.at_ns;
        while a
            .front()
            .is_some_and(|f| newest.saturating_sub(f.at_ns) > self.keep_ns)
            && a.len() > 1
        {
            a.pop_front();
        }
    }

    /// 清空錨點（輸出流重開時：舊輸出流排著的錨點不再成立）。最近一次跳轉的時刻留著。
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// 最新的一筆錨點（輸出流被外部停掉時，聲音大約停在它那一批）。
    pub fn newest(&self) -> Option<Anchor> {
        self.lock().back().copied()
    }

    /// 時刻 `t_ns` 聽到的位置；比最早的錨點還早（還沒開始輸出，或已經超過保留時間）時是 `None`。
    pub fn position_at(&self, t_ns: u64) -> Option<Position> {
        let a = self.lock();
        let anchor = a.iter().rev().find(|x| x.at_ns <= t_ns)?;
        Some(self.extrapolate(anchor, t_ns))
    }

    /// 時刻 `t_ns` 已經停住：那時聽到的不在播，而且輸出路徑上排著的（錨點時刻晚於 `t_ns` 的）也都是停在同一個位置。
    /// 錨點標的是「送到裝置播放的時刻」、在未來：剛按播放又馬上暫停時，`position_at` 先回最初那個停住的錨點，
    /// 排著的幾批播出來之後位置才又往前；只看 `playing` 會把這段當成已經停住。
    pub fn settled_at(&self, t_ns: u64) -> bool {
        let a = self.lock();
        let Some(now) = a.iter().rev().find(|x| x.at_ns <= t_ns) else {
            return false;
        };
        let now = self.extrapolate(now, t_ns);
        !now.playing
            && a.iter()
                .filter(|x| x.at_ns > t_ns)
                .all(|x| !x.playing && x.frame == now.frame)
    }

    /// 打點（tech-stack §2）：`now_ns` 這一刻按下的鍵，加上輸出裝置的校正量 `calibration_ns`
    /// （通常為負）那個時刻聽到的位置。那一刻沒有聲音在輸出路徑上（已暫停）時回傳播放頭、不扣校正。
    pub fn stamp(&self, now_ns: u64, calibration_ns: i64) -> Option<Position> {
        let now = self.position_at(now_ns)?;
        if !now.playing {
            return Some(now);
        }
        let t = now_ns.saturating_add_signed(calibration_ns);
        self.position_at(t)
    }

    /// 播放中與停止後的寬限時間內（tap-flow §2.2、§2.4）：`now_ns + calibration_ns` 那一刻實際聽到的位置，
    /// 不管現在還在不在播（停止前遲到的按鍵也照停止前聽到的位置）。
    pub fn heard_at(&self, now_ns: u64, calibration_ns: i64) -> Option<Position> {
        self.position_at(now_ns.saturating_add_signed(calibration_ns))
    }

    /// 一下打點的歸屬（tap-flow §2.2、§2.4）：`now_ns` 按下的鍵。播放中，或還在寬限期限 `live_until_ns` 內 →
    /// `now + 校正量` 那一刻聽到的位置（停止、曲尾、外部停止之前遲到的鍵照停止前聽到的）、算打點中；否則 → 現在的
    /// 播放頭、不扣校正。`pending_jump`：畫面還有一個跳轉在等寬限時間；`now + 校正量` 不早於跳轉開始聽到的時刻，
    /// 就是聽到跳轉後的位置（`jumped`），早於它的是跳轉前那一段的鍵。
    pub fn tap_heard(
        &self,
        now_ns: u64,
        calibration_ns: i64,
        live_until_ns: Option<u64>,
        pending_jump: bool,
    ) -> TapHeard {
        let playing = self.position_at(now_ns).is_some_and(|p| p.playing);
        let live = playing || live_until_ns.is_some_and(|d| now_ns <= d);
        let heard = if live {
            self.heard_at(now_ns, calibration_ns)
        } else {
            self.position_at(now_ns)
        };
        let jumped = pending_jump
            && live
            && self
                .last_jump_ns()
                .is_some_and(|j| now_ns.saturating_add_signed(calibration_ns) >= j);
        TapHeard {
            frame: heard.map(|p| p.frame),
            live,
            jumped,
        }
    }

    /// 播放的回呼：這個時刻開始聽到跳轉（或繞回）後的位置。
    pub fn mark_jump(&self, at_ns: u64) {
        self.jump_ns.store(at_ns.max(1), Ordering::Release);
    }

    /// 最近一次跳轉開始聽到的時刻（遲到的按鍵歸屬跳轉前還是跳轉後，tap-flow §2.4）。
    pub fn last_jump_ns(&self) -> Option<u64> {
        let v = self.jump_ns.load(Ordering::Acquire);
        (v != 0).then_some(v)
    }

    /// 取樣數換成毫秒（歌曲的時間）。
    pub fn frame_to_ms(&self, frame: f64) -> f64 {
        frame * 1000.0 / f64::from(self.sample_rate)
    }

    fn extrapolate(&self, a: &Anchor, t_ns: u64) -> Position {
        if !a.playing {
            return Position {
                frame: a.frame,
                playing: false,
                rate: a.rate,
            };
        }
        let dt = (t_ns - a.at_ns) as f64 / 1e9;
        Position {
            frame: a.frame + dt * f64::from(self.sample_rate) * a.rate,
            playing: true,
            rate: a.rate,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Anchor>> {
        // 持鎖的地方都不會 panic；萬一中毒，資料仍是一致的錨點序列。
        self.anchors.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `std::time::Instant` 與時鐘奈秒的對應。兩者在 WASAPI 上是同一個計數器，所以只要對一次原點、不會漂移。
#[derive(Clone, Copy, Debug)]
pub struct TimeBase {
    origin: Instant,
    origin_ns: u64,
}

impl TimeBase {
    /// 夾著 `stream_now` 前後各讀一次 `Instant`，取間隔最短的一次，原點放在兩次的中間。
    pub fn calibrate(mut stream_now: impl FnMut() -> u64) -> Self {
        let mut best: Option<(Duration, Instant, u64)> = None;
        for _ in 0..32 {
            let i0 = Instant::now();
            let s = stream_now();
            let i1 = Instant::now();
            let gap = i1 - i0;
            if best.is_none_or(|(g, _, _)| gap < g) {
                best = Some((gap, i0 + gap / 2, s));
            }
        }
        let (_, origin, origin_ns) = best.unwrap_or((Duration::ZERO, Instant::now(), 0));
        Self { origin, origin_ns }
    }

    /// 現在的時鐘奈秒。
    pub fn now_ns(&self) -> u64 {
        self.at(Instant::now())
    }

    /// `other` 的時鐘奈秒換成這一個的要加多少（兩者都是 `Instant` 的線性對應，差是常數）。
    pub fn offset_from(&self, other: &TimeBase) -> i64 {
        // 不經過 at：它在 0 以下會夾住
        let ns = |d: Duration| i128::try_from(d.as_nanos()).unwrap_or(i128::MAX);
        let gap = if other.origin >= self.origin {
            ns(other.origin - self.origin)
        } else {
            -ns(self.origin - other.origin)
        };
        let d = i128::from(self.origin_ns) - i128::from(other.origin_ns) + gap;
        i64::try_from(d).unwrap_or(if d < 0 { i64::MIN } else { i64::MAX })
    }

    /// 某個 `Instant` 的時鐘奈秒。
    pub fn at(&self, i: Instant) -> u64 {
        if i >= self.origin {
            let d = u64::try_from((i - self.origin).as_nanos()).unwrap_or(u64::MAX);
            self.origin_ns.saturating_add(d)
        } else {
            let d = u64::try_from((self.origin - i).as_nanos()).unwrap_or(u64::MAX);
            self.origin_ns.saturating_sub(d)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn offset_between_two_time_bases_is_constant() {
        let a = TimeBase::calibrate(|| 5_000_000_000);
        // 另一條輸出流的時鐘從很小的數起算、原點晚 1 ms
        let b = TimeBase {
            origin: a.origin + Duration::from_millis(1),
            origin_ns: 7,
        };
        let d = a.offset_from(&b);
        assert_eq!(d, 5_000_000_000 + 1_000_000 - 7);
        let i = a.origin + Duration::from_millis(250);
        assert_eq!(b.at(i).checked_add_signed(d).unwrap(), a.at(i));
        // 反方向是相反數
        assert_eq!(b.offset_from(&a), -d);
    }

    #[test]
    fn clear_then_parked_anchor_reads_back_at_once() {
        let c = Clock::new(48_000, Duration::from_secs(10));
        c.push(Anchor {
            at_ns: 1_000,
            frame: 0.0,
            rate: 1.0,
            playing: true,
        });
        c.push(Anchor {
            at_ns: 2_000_000_000,
            frame: 96_000.0,
            rate: 1.0,
            playing: true,
        });
        assert_eq!(c.newest().unwrap().frame, 96_000.0);
        c.clear();
        assert!(c.newest().is_none());
        assert!(c.position_at(3_000_000_000).is_none());
        c.push(Anchor {
            at_ns: 3_000_000_000,
            frame: 96_000.0,
            rate: 1.0,
            playing: false,
        });
        let p = c.position_at(3_000_000_000).unwrap();
        assert_eq!((p.frame, p.playing), (96_000.0, false));
        assert!(c.settled_at(3_000_000_000));
    }

    use super::*;

    const MS: u64 = 1_000_000;

    fn clock() -> Clock {
        Clock::new(48_000, Duration::from_secs(5))
    }

    fn anchor(at_ms: u64, frame: f64, playing: bool) -> Anchor {
        Anchor {
            at_ns: at_ms * MS,
            frame,
            rate: 1.0,
            playing,
        }
    }

    #[test]
    fn extrapolates_from_the_last_anchor_not_after_the_query() {
        let c = clock();
        c.push(anchor(100, 0.0, true));
        c.push(anchor(110, 480.0, true));
        assert_eq!(c.position_at(99 * MS), None);
        let p = c.position_at(105 * MS).unwrap();
        assert!((p.frame - 240.0).abs() < 1e-6);
        let p = c.position_at(115 * MS).unwrap();
        assert!((p.frame - 720.0).abs() < 1e-6);
    }

    #[test]
    fn a_late_key_after_a_seek_gets_the_position_heard_before_it() {
        let c = clock();
        c.push(anchor(100, 0.0, true));
        // 110 ms 起聽到的是跳轉後的位置
        c.push(anchor(110, 96_000.0, true));
        let late = c.stamp(112 * MS, -5_000_000).unwrap();
        assert!((late.frame - 336.0).abs() < 1e-6, "{late:?}");
    }

    /// 高延遲的輸出（例：藍牙，300 ms）：遲到的鍵在停止、曲尾、外部停止、跳轉、繞回之後怎麼算（tap-flow §8）。
    #[test]
    fn late_keys_with_a_300_ms_output_belong_to_what_was_heard() {
        const CAL: i64 = -300 * MS as i64;
        let frame = |ms: f64| ms * 48.0;
        // 播放中：扣 300 ms
        let c = clock();
        c.push(anchor(0, 0.0, true));
        let h = c.tap_heard(1000 * MS, CAL, None, false);
        assert!(h.live && !h.jumped && (h.frame.unwrap() - frame(700.0)).abs() < 1e-6);
        // 停止（曲尾、外部停止也一樣是停在那一格）：寬限時間內遲到的鍵照停止前聽到的、照樣算打點中
        c.push(anchor(1000, frame(1000.0), false));
        let h = c.tap_heard(1200 * MS, CAL, Some(1600 * MS), false);
        assert!(h.live && (h.frame.unwrap() - frame(900.0)).abs() < 1e-6);
        // 寬限時間過了：播放頭、不扣校正、不算打點中
        let h = c.tap_heard(1700 * MS, CAL, Some(1600 * MS), false);
        assert!(!h.live && (h.frame.unwrap() - frame(1000.0)).abs() < 1e-6);
        // 跳轉（A-B 繞回同一套）：2000 ms 起聽到 10 秒的位置
        let c = clock();
        c.push(anchor(0, 0.0, true));
        c.push(anchor(2000, frame(10_000.0), true));
        c.mark_jump(2000 * MS);
        // 2200 按下、扣 300 ms 是 1900：還在跳轉前那一段
        let h = c.tap_heard(2200 * MS, CAL, None, true);
        assert!(h.live && !h.jumped && (h.frame.unwrap() - frame(1900.0)).abs() < 1e-6);
        // 2400 按下、扣 300 ms 是 2100：已經是跳轉後
        let h = c.tap_heard(2400 * MS, CAL, None, true);
        assert!(h.jumped && (h.frame.unwrap() - frame(10_100.0)).abs() < 1e-6);
        // 沒有在等的跳轉：不算 jumped
        assert!(!c.tap_heard(2400 * MS, CAL, None, false).jumped);
    }

    #[test]
    fn paused_returns_the_playhead_without_calibration() {
        let c = clock();
        c.push(anchor(100, 0.0, true));
        c.push(anchor(110, 480.0, false));
        let p = c.stamp(200 * MS, -30_000_000).unwrap();
        assert_eq!(
            p,
            Position {
                frame: 480.0,
                playing: false,
                rate: 1.0,
            }
        );
        // 暫停前還在播放的時刻照樣推算
        let p = c.stamp(108 * MS, 0).unwrap();
        assert!(p.playing && (p.frame - 384.0).abs() < 1e-6);
    }

    /// 剛按播放又馬上暫停：排著的幾批還沒聽到時，現在「不在播」但還沒停住（studio-test 差 10 ms 的原因）。
    #[test]
    fn settled_waits_for_queued_batches_to_be_heard() {
        let c = clock();
        c.push(anchor(100, 0.0, false));
        // 播放：200 ms 起聽到；暫停：210 ms 起停在 480
        c.push(anchor(200, 0.0, true));
        c.push(anchor(210, 480.0, false));
        let p = c.position_at(150 * MS).unwrap();
        assert!(!p.playing && p.frame == 0.0);
        assert!(!c.settled_at(150 * MS));
        assert!(!c.settled_at(205 * MS));
        assert!(c.settled_at(210 * MS));
        // 暫停中每批都記一筆停在同一格的錨點：照樣算停住
        c.push(anchor(220, 480.0, false));
        assert!(c.settled_at(212 * MS));
        // 暫停中跳轉、新位置還沒聽到：還沒停住
        c.push(anchor(230, 960.0, false));
        assert!(!c.settled_at(225 * MS) && c.settled_at(230 * MS));
        assert!(!clock().settled_at(0));
    }

    #[test]
    fn rate_scales_the_song_position() {
        let c = clock();
        c.push(Anchor {
            at_ns: 0,
            frame: 1000.0,
            rate: 0.5,
            playing: true,
        });
        let p = c.position_at(10 * MS).unwrap();
        assert!((p.frame - 1240.0).abs() < 1e-6);
    }

    #[test]
    fn old_anchors_are_dropped_but_the_newest_stays() {
        let c = Clock::new(48_000, Duration::from_millis(50));
        c.push(anchor(0, 0.0, true));
        c.push(anchor(100, 4800.0, true));
        assert_eq!(c.position_at(50 * MS), None);
        assert!(c.position_at(150 * MS).is_some());
    }

    #[test]
    fn time_base_maps_instants_monotonically() {
        let base = Instant::now();
        let tb = TimeBase::calibrate(|| {
            u64::try_from(base.elapsed().as_nanos()).unwrap() + 1_000_000_000
        });
        let a = tb.now_ns();
        let b = tb.now_ns();
        assert!(b >= a);
        // 原點對得上：誤差在 1 ms 內
        let expect = u64::try_from(base.elapsed().as_nanos()).unwrap() + 1_000_000_000;
        assert!(expect.abs_diff(tb.now_ns()) < MS);
    }
}
