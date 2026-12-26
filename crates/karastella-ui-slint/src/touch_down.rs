//! 觸控的手指：最後一根按在哪裡、到現在放下過幾次；打點時，後按的手指優先。
//!
//! Slint 只把一根手指當成滑鼠：第一指還按著時，第二指按下去，按著的那個元件只收到一次「放開」，不知道第二指按在哪裡；第二指按在
//! 別的東西上時，那個東西什麼都收不到。之後一指離開，剩下的那一指再補送一次「按下」。
//!
//! - 兩指都有用的時候（時間軸的縮放與捲動、沒在打點）：照 Slint 的做法。打點區（ui/stamp.slint）與時間軸自己分辨第二指按在哪裡
//!   （[`inside`]）、收到的「按下」是補送的還是新的一下（[`count`]、[`resent`]）。
//! - 打點時（[`Turn::Last`]）：新的手指放下，先放下的那一指就讓位（[`way`]），新的照一般的「按下」送。手扶著平板、手指碰到
//!   畫面時，另一手點打點區照樣算得到；三指以上輪流打也一樣。
//! - 系統把觸控收走時（電話、從邊緣滑返回）：先讓元件收到「取消」。Slint 把單指的取消當成放開，底下的按鈕會被按到。
//!
//! 電腦在 Slint 處理之前先看一眼視窗的觸控事件（[`Fingers`]）；Android 由 Slint 的後端做同一件事（`kt_touch_down`），後端沒有
//! 這一段時照 Slint 的做法。

// 後端自己記著的時候，這裡的紀錄用不到
#![cfg_attr(kt_touch_down, allow(dead_code))]

use std::cell::Cell;
use std::time::Duration;

type P = (f32, f32);

thread_local! {
    static LAST: Cell<Option<P>> = const { Cell::new(None) };
    static COUNT: Cell<i32> = const { Cell::new(0) };
    static LIFTED: Cell<bool> = const { Cell::new(false) };
}

/// 按著這麼久才有別的手指放下：手扶著畫面，不算按了一下（和長按同樣的時間）。
const REST: Duration = Duration::from_millis(500);

/// 這個視窗現在怎麼看兩根以上的手指。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// 不在最上面（單一視窗疊著好幾層時，看別的視窗）
    Away,
    /// 照 Slint 的做法
    Both,
    /// 後按的手指優先
    Last {
        /// 兩指都在這一段（上、下，視窗座標）裡時例外：那是手勢。沒有這種地方＝兩個數一樣
        gesture: (f32, f32),
        /// 先放下的那一指正按著一個按鈕（`Kit.on-button`）
        button: bool,
    },
}

/// 新的手指放下時，先放下的那一指怎麼辦。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// 照 Slint 的做法
    Stay,
    /// 當成放開：剛按下的按鈕算按了一下
    Release,
    /// 取消：手扶著畫面，不算
    Cancel,
}

/// 新的手指放在 `now`，Slint 知道的、還按著的是 `held`（位置、按了多久；照放下的順序）。
#[must_use]
pub fn way(turn: Turn, held: &[(P, Duration)], now: P) -> Way {
    let Turn::Last { gesture, button } = turn else {
        return Way::Stay;
    };
    let Some(last) = held.last() else {
        return Way::Stay;
    };
    let inside = |p: P| p.1 >= gesture.0 && p.1 < gesture.1;
    if inside(now) && held.iter().all(|f| inside(f.0)) {
        Way::Stay
    } else if button && last.1 < REST {
        Way::Release
    } else {
        // 按在歌詞上的不算：連續打點時手扶到畫面，馬上就有下一下打點，算了游標會跳走
        Way::Cancel
    }
}

/// 記下一根手指剛按下的位置（視窗座標，邏輯像素）。
pub fn note(x: f32, y: f32) {
    LAST.with(|l| l.set(Some((x, y))));
    COUNT.with(|c| c.set(c.get().checked_add(1).unwrap_or(0)));
    LIFTED.with(|l| l.set(false));
}

/// 記下一根手指剛離開。
pub fn lifted() {
    LIFTED.with(|l| l.set(true));
}

/// 現在收到的觸控「按下」是不是補送的：真的放下手指時，緊接著的就是那一下；手指離開時收到的「按下」是還按著的那一指補送的。
/// Android 不知道（它的後端在手勢之後不補送；其餘的看 [`count`]）：回 false。
#[must_use]
pub fn resent() -> bool {
    cfg!(not(target_os = "android")) && LIFTED.with(Cell::get)
}

/// 到現在放下過幾次手指；不知道時 −1。
#[must_use]
pub fn count() -> i32 {
    #[cfg(kt_touch_down)]
    return i_slint_backend_android_activity::touch_down_count();
    #[cfg(not(kt_touch_down))]
    if cfg!(target_os = "android") {
        -1
    } else {
        COUNT.with(Cell::get)
    }
}

/// 最後按下的那根手指在不在這一塊裡；不知道時當作在。
#[must_use]
pub fn inside(x: f32, y: f32, w: f32, h: f32) -> bool {
    #[cfg(kt_touch_down)]
    let last = i_slint_backend_android_activity::last_touch_down();
    #[cfg(not(kt_touch_down))]
    let last = LAST.with(Cell::get);
    last.is_none_or(|(a, b)| (x..x + w).contains(&a) && (y..y + h).contains(&b))
}

/// 接上畫面（有打點區的視窗：編輯器、播放器）。`name`＝哪一種視窗；同一種的再開一次時換掉前一個。
pub fn wire(
    window: &slint::Window,
    kit: &crate::Kit<'_>,
    name: &'static str,
    turn: impl Fn() -> Turn + 'static,
) {
    kit.on_finger_inside(inside);
    kit.on_touch_count(count);
    kit.on_touch_resent(resent);
    watch(window, name, turn);
}

#[cfg(all(target_os = "android", not(kt_touch_down)))]
fn watch(_: &slint::Window, _: &'static str, _: impl Fn() -> Turn + 'static) {}

#[cfg(kt_touch_down)]
fn watch(_: &slint::Window, name: &'static str, turn: impl Fn() -> Turn + 'static) {
    use i_slint_backend_android_activity as backend;
    use std::cell::RefCell;

    type Turns = Vec<(&'static str, Box<dyn Fn() -> Turn>)>;
    thread_local!(static TURNS: RefCell<Turns> = const { RefCell::new(Vec::new()) });
    TURNS.with(|t| {
        let mut t = t.borrow_mut();
        t.retain(|x| x.0 != name);
        // 編輯器疊在播放器上面：先看編輯器
        let at = if name == "studio" { 0 } else { t.len() };
        t.insert(at, (name, Box::new(turn)));
    });
    backend::set_touch_way(|held, now| {
        let turn = TURNS.with(|t| {
            let t = t.borrow();
            t.iter().map(|x| (x.1)()).find(|x| *x != Turn::Away)
        });
        match way(turn.unwrap_or(Turn::Both), held, now) {
            Way::Stay => backend::TouchWay::Stay,
            Way::Release => backend::TouchWay::Release,
            Way::Cancel => backend::TouchWay::Cancel,
        }
    });
}

/// Slint 知道的、還按著的手指。Slint 處理每一筆觸控之前先看（[`Fingers::before`]）。
#[cfg(not(target_os = "android"))]
pub struct Fingers<I> {
    /// （哪一根, 在哪裡, 什麼時候放下）
    held: Vec<(I, P, Duration)>,
}

#[cfg(not(target_os = "android"))]
impl<I> Default for Fingers<I> {
    fn default() -> Self {
        Self { held: Vec::new() }
    }
}

#[cfg(not(target_os = "android"))]
impl<I: PartialEq> Fingers<I> {
    /// `now`＝從任何一刻起算的時間。
    pub fn before(
        &mut self,
        w: &slint::Window,
        (id, at): (I, P),
        phase: i_slint_core::input::TouchPhase,
        now: Duration,
        turn: Turn,
    ) {
        use i_slint_core::input::TouchPhase;
        match phase {
            TouchPhase::Started => {
                self.held.retain(|f| f.0 != id);
                let held: Vec<(P, Duration)> = self
                    .held
                    .iter()
                    .map(|f| (f.1, now.saturating_sub(f.2)))
                    .collect();
                let way = way(turn, &held, at);
                if way != Way::Stay {
                    let last = held.last().map(|f| f.0);
                    let_go(w, last.filter(|_| way == Way::Release));
                    self.held.clear();
                }
                self.held.push((id, at, now));
                note(at.0, at.1);
            }
            TouchPhase::Moved => {
                if let Some(f) = self.held.iter_mut().find(|f| f.0 == id) {
                    f.1 = at;
                }
            }
            TouchPhase::Ended => {
                self.held.retain(|f| f.0 != id);
                lifted();
            }
            TouchPhase::Cancelled => {
                self.held.clear();
                let_go(w, None);
                lifted();
            }
        }
    }
}

/// 讓 Slint 忘掉按著的手指：`at`＝在那裡放開（算按了一下）；None＝取消。之後這幾根手指的事件 Slint 不認得，不會有反應。
#[cfg(not(target_os = "android"))]
fn let_go(w: &slint::Window, at: Option<P>) {
    use i_slint_core::input::{TouchHistory, TouchPhase};
    use i_slint_core::lengths::LogicalPoint;
    use i_slint_core::platform::InternalEvent;
    use slint::platform::{PointerEventButton, WindowEvent};

    w.dispatch_event(match at {
        Some((x, y)) => WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        },
        None => WindowEvent::PointerExited,
    });
    // 編號是 Slint 配的（從 0 起、離開了就再用），這裡不知道是哪幾個：沒按著的取消了也沒有事。
    // 單指的取消會送一次「放開」：放在畫面外面，不碰到東西
    for id in 0..16 {
        w.dispatch_event(WindowEvent::internal(InternalEvent::Touch {
            id,
            position: LogicalPoint::new(-10_000.0, -10_000.0),
            phase: TouchPhase::Cancelled,
            event_time: None,
            history: TouchHistory::default(),
        }));
    }
}

#[cfg(not(target_os = "android"))]
fn watch(window: &slint::Window, _: &'static str, turn: impl Fn() -> Turn + 'static) {
    use i_slint_core::input::TouchPhase;
    use slint::winit_030::winit::event::{TouchPhase as Phase, WindowEvent};
    use slint::winit_030::{EventResult, WinitWindowAccessor};
    let start = std::time::Instant::now();
    let mut fingers = Fingers::default();
    window.on_winit_window_event(move |w, e| {
        if let WindowEvent::Touch(t) = e {
            let k = f64::from(w.scale_factor().max(0.1));
            let at = ((t.location.x / k) as f32, (t.location.y / k) as f32);
            let phase = match t.phase {
                Phase::Started => TouchPhase::Started,
                Phase::Moved => TouchPhase::Moved,
                Phase::Ended => TouchPhase::Ended,
                Phase::Cancelled => TouchPhase::Cancelled,
            };
            let who = ((t.device_id, t.id), at);
            fingers.before(w, who, phase, start.elapsed(), turn());
        }
        EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::{Duration, Turn, Way, way};

    #[test]
    fn inside_the_pad() {
        assert!(super::inside(0.0, 0.0, 1.0, 1.0), "還不知道時當作在");
        super::note(50.0, 20.0);
        assert!(super::inside(40.0, 10.0, 20.0, 20.0));
        assert!(!super::inside(60.0, 10.0, 20.0, 20.0));
        assert!(!super::inside(40.0, 30.0, 20.0, 20.0));
        let n = super::count();
        assert_eq!(super::count(), n, "沒有再放下手指");
        super::note(50.0, 20.0);
        assert_eq!(super::count(), n + 1, "按在同一個地方也算一次");
        assert!(!super::resent(), "剛放下的手指");
        super::lifted();
        assert!(super::resent(), "手指離開時收到的按下是補送的");
        super::note(50.0, 20.0);
        assert!(!super::resent());
    }

    #[test]
    fn the_last_finger_wins_except_for_two_on_the_timeline() {
        let ms = Duration::from_millis;
        let (quick, rest) = (ms(80), ms(900));
        let (line, pad) = ((100.0, 550.0), (100.0, 700.0));
        let last = |gesture, button| Turn::Last { gesture, button };
        let tap = last((500.0, 600.0), false);
        assert_eq!(way(tap, &[], pad), Way::Stay, "只有一指");
        assert_eq!(way(tap, &[(pad, quick)], pad), Way::Cancel, "兩手輪流");
        assert_eq!(way(tap, &[(line, quick)], line), Way::Stay, "兩指縮放");
        for t in [quick, rest] {
            assert_eq!(
                way(tap, &[(line, t)], pad),
                Way::Cancel,
                "手扶著、另一手打點"
            );
        }
        let full = last((0.0, 0.0), false);
        assert_eq!(
            way(full, &[(line, quick)], line),
            Way::Cancel,
            "沒有手勢的畫面"
        );
        // 按著按鈕
        let button = last((0.0, 0.0), true);
        assert_eq!(way(button, &[(pad, quick)], pad), Way::Release);
        assert_eq!(
            way(button, &[(pad, rest)], pad),
            Way::Cancel,
            "按很久＝扶著"
        );
        assert_eq!(
            way(button, &[(line, rest), (line, quick)], pad),
            Way::Release,
            "看最後放下的那一指"
        );
        for t in [Turn::Both, Turn::Away] {
            assert_eq!(way(t, &[(pad, quick)], pad), Way::Stay);
        }
    }
}
