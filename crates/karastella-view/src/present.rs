//! 把顯示時間軸交給渲染端。Qt 版 `apps/karastella_lyrics/presenter.py` 的 Rust 版，規則相同。
//!
//! - 對時（[`Follower`] 的 [`Sync`]）：歌曲的位置減掉偏移＝歌詞的時間；取那個時刻的顯示視圖顯示，並把下一份先排在後面那一頁
//!   （到換頁的時刻由繪製端自己換；主執行緒卡住時照常）。
//! - 換好頁（[`Presenter::page_switched`]）：補再下一份；這一次自然重排順便修小誤差（[`Follower::next_rate`]）。
//!   速率沒變時正在掃的那一句不重排（慢的電腦上「其中一句突然變晚」的修正）。
//! - 偏移＝全域時間偏移＋播放器預設偏移＋本首微調（正值＝歌詞延後；lyrics-ui §3.4）；改了只重新對時，不重建時間軸。
//! - 沒有歌詞時顯示一行訊息（曲名、找不到歌詞…），或什麼都不顯示。
//!
//! 渲染端與顯示時間軸都是 trait：Slint 的畫面、測試用的假渲染端都接得上。

use crate::follow::{Follower, Sync};

/// 顯示時間軸：某個時刻（歌詞的毫秒）要顯示的那一份，與它從哪裡開始、到哪裡換下一份（沒有下一份時 None）。
pub trait Timeline {
    type Scene;
    fn scene_at(&self, t: i64) -> (Self::Scene, i64, Option<i64>);
    /// 點一下對齊（核心 `Display::align_offset`）：按下時歌曲的位置與當時的總偏移 →
    /// （那一句的開頭, 對齊之後的總偏移）；附近沒有一句的開頭時 None。
    fn align_offset(&self, _song_pos: i64, _offset: i64) -> Option<(i64, i64)> {
        None
    }
}

/// 示範文字停在哪一刻（毫秒；Qt 版 presenter.py 的 `DEMO_AT_MS` 同值）。
pub const DEMO_AT_MS: i64 = 1_000;

/// 點一下對齊沒有改的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignMiss {
    /// 沒有歌詞，或還沒有播放器的位置
    NoLyrics,
    /// 前後 8 秒內沒有一句的開頭
    NoLine,
}

/// 渲染端。`anchor`＝這個時間是哪一刻（單調時鐘的毫秒）的值：建頁、排字花的時間由渲染端補回去。
pub trait Host<S> {
    /// 立刻顯示這一份，從歌詞的 `clock_ms` 起照 `rate` 走（`playing` 時）。
    fn show(&mut self, scene: S, clock_ms: i64, playing: bool, rate: f64, anchor: f64);
    /// 只有一行訊息（`idle`＝淡色；空字串＝什麼都不顯示）。
    fn show_message(&mut self, text: &str, idle: bool);
    /// 下一份排在後面那一頁，並把前面那一頁也照 `clock_ms` 重排（速率改了時）。
    fn queue_next(
        &mut self,
        scene: S,
        at: i64,
        clock_ms: i64,
        playing: bool,
        rate: f64,
        anchor: f64,
    );
    /// 下一份排在後面那一頁；前面那一頁照原本排的繼續跑。
    fn queue_back(
        &mut self,
        scene: S,
        at: i64,
        clock_ms: i64,
        playing: bool,
        rate: f64,
        anchor: f64,
    );
    /// 只改目前那一頁的時間與速率（沒有下一份時）。
    fn sync(&mut self, clock_ms: i64, playing: bool, rate: f64, anchor: f64);
}

/// 最近一次對時（記錄與測試用）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Applied {
    pub t: i64,
    pub playing: bool,
    pub rate: f64,
}

pub struct Presenter<D: Timeline, H: Host<D::Scene>> {
    pub host: H,
    pub follower: Follower,
    clock: Box<dyn Fn() -> f64>,
    display: Option<D>,
    pub offset: f64,
    cur_hi: Option<i64>,
    next_hi: Option<i64>,
    pub syncs: u32,
    pub last: Option<Applied>,
    last_message: (String, bool),
    demo: Option<D::Scene>,
}

impl<D: Timeline, H: Host<D::Scene>> Presenter<D, H>
where
    D::Scene: Clone,
{
    /// `clock`：單調時鐘的毫秒（和 [`Sync::at`] 同一個時鐘）。
    pub fn new(host: H, follower: Follower, clock: Box<dyn Fn() -> f64>) -> Self {
        Self {
            host,
            follower,
            clock,
            display: None,
            offset: 0.0,
            cur_hi: None,
            next_hi: None,
            syncs: 0,
            last: None,
            last_message: (String::new(), false),
            demo: None,
        }
    }

    // ── 內容

    /// 換一份顯示時間軸（換曲、重讀、改了顯示的設定）；None＝沒有歌詞。之後呼叫端照目前的狀態對時一次。
    pub fn set_display(&mut self, display: Option<D>) {
        self.display = display;
        self.cur_hi = None;
        self.next_hi = None;
    }

    pub fn show_message(&mut self, text: &str, idle: bool) {
        self.display = None;
        self.cur_hi = None;
        self.next_hi = None;
        self.last_message = (text.to_string(), idle);
        self.show_idle();
    }

    fn show_idle(&mut self) {
        if let Some(demo) = self.demo.clone() {
            // 設定畫面開著：沒有歌詞時顯示示範文字（lyrics-ui §3），停在唱到一半的地方——未唱、已唱的顏色都看得到
            self.host.show(demo, DEMO_AT_MS, false, 1.0, (self.clock)());
            return;
        }
        let (text, idle) = self.last_message.clone();
        self.host.show_message(&text, idle);
    }

    /// 設定畫面開著時的示範文字（None＝關掉）；有歌詞時照常顯示歌詞。
    pub fn set_demo(&mut self, scene: Option<D::Scene>) {
        self.demo = scene;
        self.refresh();
    }

    /// 照目前的內容重畫（字型、樣式改了）：有歌詞照目前的位置重新對時，沒有就再顯示一次訊息或示範文字。
    pub fn refresh(&mut self) {
        if self.display.is_some() {
            if self.follower.shown.is_some() {
                self.resync();
            }
            return;
        }
        self.show_idle();
    }

    /// 偏移改了：照畫面目前的位置重新對時（不重建時間軸）。
    pub fn set_offset(&mut self, ms: f64) {
        self.offset = ms;
        self.resync();
    }

    /// 點一下對齊：照現在畫面上歌曲的位置對齊最近的一句開頭，回對齊之後的總偏移（還沒套用；呼叫端換算成本首微調）。
    pub fn align_now(&self) -> Result<i64, AlignMiss> {
        let (Some(d), Some(_)) = (self.display.as_ref(), self.follower.shown) else {
            return Err(AlignMiss::NoLyrics);
        };
        let pos = self.follower.displayed((self.clock)()).round() as i64;
        d.align_offset(pos, self.offset.round() as i64)
            .map(|(_, total)| total)
            .ok_or(AlignMiss::NoLine)
    }

    pub fn resync(&mut self) {
        let Some(shown) = self.follower.shown else {
            return;
        };
        let now = (self.clock)();
        let pos = self.follower.displayed(now);
        self.apply_at(pos, shown.playing, shown.rate, now);
    }

    // ── 對時

    pub fn lyric_time(&self, song_pos: f64) -> i64 {
        (song_pos - self.offset).round() as i64
    }

    /// 照 Follower 的決定對時。
    pub fn apply(&mut self, sync: Option<Sync>) {
        if let Some(s) = sync {
            self.apply_at(s.pos, s.playing, s.rate, s.at);
        }
    }

    fn apply_at(&mut self, pos: f64, playing: bool, rate: f64, at: f64) {
        let Some(display) = &self.display else {
            return;
        };
        let t = self.lyric_time(pos);
        let (scene, _lo, hi) = display.scene_at(t);
        self.host.show(scene, t, playing, rate, at);
        self.syncs += 1;
        self.last = Some(Applied { t, playing, rate });
        self.cur_hi = hi;
        self.queue(t, playing, rate, at, false);
    }

    /// 下一份排在後面那一頁。`front`＝前面那一頁也照 `t` 重排（速率改了）；否則前面那一頁照原本排的繼續跑。
    fn queue(&mut self, t: i64, playing: bool, rate: f64, at: f64, front: bool) {
        let (Some(cur_hi), Some(display)) = (self.cur_hi, &self.display) else {
            self.next_hi = None;
            return;
        };
        let (scene, _lo, hi) = display.scene_at(cur_hi);
        if front {
            self.host.queue_next(scene, cur_hi, t, playing, rate, at);
        } else {
            self.host.queue_back(scene, cur_hi, t, playing, rate, at);
        }
        self.next_hi = hi;
    }

    /// 繪製端換好頁了：再下一份排上去；這一段順便修小誤差。
    pub fn page_switched(&mut self) {
        if self.display.is_none() {
            return;
        }
        let now = (self.clock)();
        self.cur_hi = self.next_hi;
        let playing = self.follower.shown.is_some_and(|s| s.playing);
        let span = self.cur_hi.map_or(0.0, |hi| {
            (hi - self.lyric_time(self.follower.displayed(now))) as f64
        });
        let rate = if playing {
            self.follower.next_rate(now, span)
        } else {
            1.0
        };
        let t = self.lyric_time(self.follower.displayed(now));
        if self.cur_hi.is_none() {
            self.next_hi = None;
            if rate != 1.0 {
                self.host.sync(t, playing, rate, now);
            }
            return;
        }
        // 速率沒變：正在掃的那一句不重排（重排會讓它往回跳一下、晚掉建頁的時間），只補後面那一頁
        self.queue(t, playing, rate, now, rate != 1.0);
    }
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_lyrics_presenter.py`：不開視窗，假的渲染端只記呼叫。
    use super::*;
    use crate::follow::State;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Debug, PartialEq)]
    enum Call {
        Show { clock_ms: i64, anchor: f64 },
        QueueNext { at: i64, rate: f64, anchor: f64 },
        QueueBack { at: i64, anchor: f64 },
        Sync,
        Message,
    }

    #[derive(Default)]
    struct FakeHost {
        calls: Vec<Call>,
    }

    impl Host<()> for FakeHost {
        fn show(&mut self, _: (), clock_ms: i64, _: bool, _: f64, anchor: f64) {
            self.calls.push(Call::Show { clock_ms, anchor });
        }
        fn show_message(&mut self, _: &str, _: bool) {
            self.calls.push(Call::Message);
        }
        fn queue_next(&mut self, _: (), at: i64, _: i64, _: bool, rate: f64, anchor: f64) {
            self.calls.push(Call::QueueNext { at, rate, anchor });
        }
        fn queue_back(&mut self, _: (), at: i64, _: i64, _: bool, _: f64, anchor: f64) {
            self.calls.push(Call::QueueBack { at, anchor });
        }
        fn sync(&mut self, _: i64, _: bool, _: f64, _: f64) {
            self.calls.push(Call::Sync);
        }
    }

    /// 每 1000 ms 一頁。
    struct FakeDisplay;
    impl Timeline for FakeDisplay {
        type Scene = ();
        fn scene_at(&self, t: i64) -> ((), i64, Option<i64>) {
            let lo = t.div_euclid(1000) * 1000;
            ((), lo, Some(lo + 1000))
        }
    }

    fn setup() -> (Rc<Cell<f64>>, Presenter<FakeDisplay, FakeHost>) {
        let now = Rc::new(Cell::new(5_000.0));
        let n = now.clone();
        let mut p = Presenter::new(
            FakeHost::default(),
            Follower::new(),
            Box::new(move || n.get()),
        );
        p.set_display(Some(FakeDisplay));
        (now, p)
    }

    fn start(now: &Rc<Cell<f64>>, p: &mut Presenter<FakeDisplay, FakeHost>) {
        let t = now.get();
        p.follower.set_state(State::Play, t);
        p.follower.position(0.0, t, t);
        let s = p.follower.position(100.0, t, t);
        p.apply(s);
    }

    #[test]
    fn every_call_says_when_its_time_was_taken() {
        let (now, mut p) = setup();
        start(&now, &mut p);
        assert_eq!(
            p.host.calls,
            vec![
                Call::Show {
                    clock_ms: 100,
                    anchor: 5000.0
                },
                Call::QueueBack {
                    at: 1000,
                    anchor: 5000.0
                }
            ]
        );
    }

    #[test]
    fn a_natural_page_switch_does_not_restart_the_line_being_swept() {
        let (now, mut p) = setup();
        start(&now, &mut p);
        p.host.calls.clear();
        // 換好頁（繪製端）：沒有要修的誤差 → 只補後面那一頁
        now.set(now.get() + 900.0);
        p.page_switched();
        assert_eq!(
            p.host.calls,
            vec![Call::QueueBack {
                at: 2000,
                anchor: 5900.0
            }]
        );
        // 有小誤差要用速率修：前面那一頁照新的速率重排（照樣帶著時刻）
        p.host.calls.clear();
        p.follower.error = 30.0;
        now.set(now.get() + 1000.0);
        p.page_switched();
        match p.host.calls.as_slice() {
            [Call::QueueNext { rate, anchor, .. }] => {
                assert!(*rate != 1.0);
                assert!((anchor - 6900.0).abs() < 1e-9);
            }
            other => panic!("要重排前面那一頁：{other:?}"),
        }
    }

    #[test]
    fn no_lyrics_shows_the_message_and_ignores_syncs() {
        let (now, mut p) = setup();
        p.show_message("找不到歌詞", true);
        let t = now.get();
        p.follower.set_state(State::Play, t);
        p.follower.position(0.0, t, t);
        let s = p.follower.position(100.0, t, t);
        p.apply(s);
        assert_eq!(p.host.calls, vec![Call::Message]);
        assert!(!p.host.calls.iter().any(|c| matches!(c, Call::Sync)));
    }
}
