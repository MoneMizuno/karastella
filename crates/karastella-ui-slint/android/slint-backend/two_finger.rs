//! 兩指平行移動也算手勢（Karastella 的修改；上游沒有）。
//!
//! i-slint-core 只在兩指的距離變了 8 px 或轉了 5 度才開始送 `PinchGesture`：兩指一起平移（捲動、調高度）時兩者都不變，
//! 整段動作會被吃掉。這裡照同一套規則看它認出來沒有；兩指中間移了 [`SLOP`] 還沒認出來，就把第二指的位置固定往外偏一點，
//! 讓它認出來。偏的量到這次手勢結束都不變，所以縮放的比例仍照兩指真的張開多少。
//!
//! 另外：手勢結束時兩指不會同時離開，上游會替還在的那一指補一次「按下」，它離開時就變成點了底下的東西。認出手勢之後，
//! 先離開的那一指改用「取消」送（[`TwoFinger::up`]），上游就不補。

use std::time::{Duration, Instant};

type P = (f32, f32);

/// 新的手指放下時，先放下的那一指怎麼辦（App 決定；[`set_touch_way`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchWay {
    /// 照 i-slint-core 的做法（兩指手勢）
    Stay,
    /// 當成放開
    Release,
    /// 取消
    Cancel,
}

/// （還按著的手指：位置、按了多久；照放下的順序）、新的手指放在哪裡
pub type AskWay = fn(&[(P, Duration)], P) -> TouchWay;

static WAY: std::sync::Mutex<Option<AskWay>> = std::sync::Mutex::new(None);

/// 新的手指放下、還有別的手指按著時先問 `f`。在畫面的執行緒上叫。
pub fn set_touch_way(f: AskWay) {
    if let Ok(mut g) = WAY.lock() {
        *g = Some(f);
    }
}

/// 最後一根手指按在哪裡（視窗座標，邏輯像素）。i-slint-core 只把一根手指當成滑鼠：第二指按下時元件只收到「放開」，
/// 不知道它按在哪裡；App 的打點區照這個判斷是不是按在那一區。
static LAST_DOWN: std::sync::Mutex<Option<P>> = std::sync::Mutex::new(None);

pub fn last_touch_down() -> Option<P> {
    LAST_DOWN.lock().ok().and_then(|g| *g)
}

/// 到現在放下過幾次手指（每一指都算）。元件收到的「按下」可能是還按著的那一指補送的：次數沒變就是補送的。
static DOWNS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub fn touch_down_count() -> i32 {
    DOWNS.load(std::sync::atomic::Ordering::Relaxed) & i32::MAX
}

/// 和 i-slint-core 的 `PINCH_THRESHOLD`、`ROTATION_THRESHOLD` 相同（升級 Slint 時核對）
const PINCH: f32 = 8.0;
const ROTATION: f32 = 5.0;
/// 兩指中間移了多少（邏輯像素）才算平移：手指放著的小晃動不算
const SLOP: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// 兩指剛放下，還不知道要做什麼
    Watching,
    /// 上游自己認出來了（張開、捏合、轉動）：不插手
    Known,
    /// 不只兩指、或放開過一指：不插手
    Leave,
    /// 第二指固定偏這麼多
    Shift(P),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TwoFinger {
    /// （手指, 放下的位置, 現在的位置）
    fingers: Vec<(i32, P, P)>,
    /// 什麼時候放下
    since: Vec<(i32, Instant)>,
    state: Option<State>,
}

fn dist(a: P, b: P) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

impl TwoFinger {
    /// 新的手指放在 `at`（還沒記進來）：先放下的怎麼辦；當成放開時連同最後那一指的位置。
    pub(crate) fn way(&self, at: P) -> (TouchWay, Option<P>) {
        let held: Vec<(P, Duration)> = self
            .fingers
            .iter()
            .map(|f| {
                let since = self.since.iter().find(|s| s.0 == f.0);
                (f.2, since.map_or(Duration::ZERO, |s| s.1.elapsed()))
            })
            .collect();
        let Some(last) = held.last() else {
            return (TouchWay::Stay, None);
        };
        let ask = WAY.lock().ok().and_then(|g| *g);
        let way = ask.map_or(TouchWay::Stay, |f| f(&held, at));
        (way, (way == TouchWay::Release).then_some(last.0))
    }

    pub(crate) fn down(&mut self, id: i32, at: P) {
        DOWNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut g) = LAST_DOWN.lock() {
            *g = Some(at);
        }
        self.fingers.retain(|f| f.0 != id);
        self.fingers.push((id, at, at));
        self.since.retain(|s| s.0 != id);
        self.since.push((id, Instant::now()));
        self.state = match self.fingers.len() {
            1 => None,
            2 => {
                // 上游從第二指放下那一刻量起
                self.fingers[0].1 = self.fingers[0].2;
                Some(State::Watching)
            }
            _ => Some(State::Leave),
        };
    }

    /// 一指離開。回 true＝手勢認出來過、另一指還在：這一指用「取消」送。
    pub(crate) fn up(&mut self, id: i32) -> bool {
        let cancel = self.fingers.len() == 2
            && matches!(self.state, Some(State::Known | State::Shift(_)));
        self.fingers.retain(|f| f.0 != id);
        self.since.retain(|s| s.0 != id);
        // 三指放掉一指之後不重新看：上游也要等兩指都放開
        self.state = (!self.fingers.is_empty()).then_some(State::Leave);
        cancel
    }

    /// 這一指移到 `at`：回要送給上游的位置。
    pub(crate) fn moved(&mut self, id: i32, at: P) -> P {
        let Some(k) = self.fingers.iter().position(|f| f.0 == id) else {
            return at;
        };
        self.fingers[k].2 = at;
        if self.state == Some(State::Watching) {
            let (a, b) = (self.fingers[0], self.fingers[1]);
            let (d0, d) = (dist(a.1, b.1), dist(a.2, b.2));
            let angle = |p: P, q: P| (q.1 - p.1).atan2(q.0 - p.0).to_degrees();
            let turned = {
                let t = (angle(a.2, b.2) - angle(a.1, b.1)).rem_euclid(360.0);
                t.min(360.0 - t)
            };
            if (d - d0).abs() > PINCH || turned > ROTATION {
                self.state = Some(State::Known);
            }
        }
        match self.state {
            Some(State::Shift(s)) if k == 1 => (at.0 + s.0, at.1 + s.1),
            _ => at,
        }
    }

    /// 這一筆事件裡每一指都更新完了：看要不要開始偏（從下一筆起）。
    pub(crate) fn settled(&mut self) {
        if self.state != Some(State::Watching) {
            return;
        }
        let (a, b) = (self.fingers[0], self.fingers[1]);
        let mid = |p: P, q: P| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
        if dist(mid(a.1, b.1), mid(a.2, b.2)) <= SLOP {
            return;
        }
        let (d0, d) = (dist(a.1, b.1), dist(a.2, b.2));
        if d < 1.0 {
            return;
        }
        let out = (d0 + PINCH + 2.0 - d) / d;
        self.state = Some(State::Shift(((b.2.0 - a.2.0) * out, (b.2.1 - a.2.1) * out)));
    }
}
