//! 文字大小：歌詞表、文字面板、翻譯面板各自一份縮放（studio-ergonomics §3；Qt 版 `apps/karastella_studio/viewprefs.py`）。
//!
//! - 「檢視 ▸ 文字大小 ▸ 放大／縮小／重設」作用在有焦點的那一區，焦點不在這三區時是歌詞表；歌詞表與翻譯面板上 Ctrl＋滾輪也縮放
//!   （高解析度的滾輪累積到一格才算）。範圍 50～200、一次 10（PV-56）。
//! - 記在介面狀態（`state/ui.json` 的 `zoom`，每個工作區一份；和 Qt 版同一個鍵）；舊的 `[general] text_scale` 只當還沒記過時的起始值。
//! - 狀態列寫最近有焦點那一區的比例（「表 100%」），不是 100% 時加粗，點一下回 100%。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Map, Value as Json};

/// 三區在介面狀態裡的鍵（順序＝[`Area`]）。
const KEYS: [&str; 3] = ["table", "text", "translation"];
/// 縮放的範圍與一格（百分比）。
pub const RANGE: (i64, i64, i64) = (50, 200, 10);
const STATE_KEY: &str = "zoom";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Table = 0,
    Text = 1,
    Translation = 2,
}

fn t(s: &str) -> String {
    crate::tc("ViewPrefs", "", s)
}

/// 這一區的名字（狀態列的訊息用）。
fn title(a: Area) -> String {
    t(match a {
        Area::Table => "歌詞表",
        Area::Text => "文字面板",
        Area::Translation => "翻譯面板",
    })
}

/// 狀態列右邊那一欄的字。
#[must_use]
pub fn label(a: Area, percent: i64) -> String {
    let n = percent.to_string();
    crate::tf(
        "ViewPrefs",
        match a {
            Area::Table => "表 {0}%",
            Area::Text => "文字 {0}%",
            Area::Translation => "翻譯 {0}%",
        },
        &[&n],
    )
}

/// 這個工作區記的三區縮放；沒記過、超出範圍的用 `start`。
#[must_use]
pub fn stored(state: &Map<String, Json>, workspace: &str, start: i64) -> [i64; 3] {
    let saved = state.get(STATE_KEY).and_then(|z| z.get(workspace));
    KEYS.map(|k| {
        saved
            .and_then(|m| m.get(k))
            .and_then(Json::as_i64)
            .filter(|v| (RANGE.0..=RANGE.1).contains(v))
            .unwrap_or(start)
    })
}

/// 寫回介面狀態（讀改寫：別的工作區、其他鍵照留）。
pub fn store(state: &mut Map<String, Json>, workspace: &str, scales: &[i64; 3]) {
    let mut zoom = match state.remove(STATE_KEY) {
        Some(Json::Object(m)) => m,
        _ => Map::new(),
    };
    let one: Map<String, Json> = KEYS
        .iter()
        .zip(scales)
        .map(|(k, v)| ((*k).to_string(), Json::from(*v)))
        .collect();
    zoom.insert(workspace.into(), Json::Object(one));
    state.insert(STATE_KEY.into(), Json::Object(zoom));
}

type State = Map<String, Json>;
/// 存介面狀態；存不進去時回原因的代碼。
type Save = Rc<dyn Fn(&State) -> Result<(), String>>;

/// 主視窗交給它的東西。
pub struct Host {
    /// 有焦點的那一區（不在三區時 None）
    pub focus: Rc<dyn Fn() -> Option<Area>>,
    /// 換上縮放（1.0＝100%）
    pub apply: Rc<dyn Fn(Area, f32)>,
    pub load_state: Rc<dyn Fn() -> State>,
    pub save_state: Save,
    pub status: Rc<dyn Fn(&str)>,
}

pub struct Zoom {
    host: Host,
    /// 還沒記過時的起始值（舊的 `[general] text_scale`）
    start: i64,
    workspace: RefCell<String>,
    scales: Cell<[i64; 3]>,
    /// 狀態列寫的那一區（最近有焦點、或最近改過的）
    shown: Cell<Area>,
    /// 滾輪還沒湊滿一格的量
    wheel: Cell<[f64; 3]>,
}

impl Zoom {
    pub fn new(host: Host, start: i64, workspace: &str) -> Rc<Zoom> {
        let start = if (RANGE.0..=RANGE.1).contains(&start) {
            start
        } else {
            100
        };
        let z = Rc::new(Zoom {
            scales: Cell::new(stored(&(host.load_state)(), workspace, start)),
            host,
            start,
            workspace: RefCell::new(workspace.into()),
            shown: Cell::new(Area::Table),
            wheel: Cell::new([0.0; 3]),
        });
        z.apply_all();
        z
    }

    fn apply_all(&self) {
        let s = self.scales.get();
        for a in [Area::Table, Area::Text, Area::Translation] {
            (self.host.apply)(a, s[a as usize] as f32 / 100.0);
        }
    }

    /// 切換工作區：換成那個工作區記的縮放。
    pub fn use_workspace(&self, key: &str) {
        if *self.workspace.borrow() == key {
            return;
        }
        *self.workspace.borrow_mut() = key.into();
        let scales = stored(&(self.host.load_state)(), key, self.start);
        if scales != self.scales.get() {
            self.scales.set(scales);
            self.apply_all();
        }
    }

    fn save(&self, state: &State) {
        if let Err(code) = (self.host.save_state)(state) {
            (self.host.status)(&crate::tf("ViewPrefs", "設定未能儲存（{0}）。", &[&code]));
        }
    }

    /// 目前的配置另存成這個工作區：現在的縮放一起存過去。
    pub fn saved_as(&self, key: &str) {
        *self.workspace.borrow_mut() = key.into();
        let mut state = (self.host.load_state)();
        store(&mut state, key, &self.scales.get());
        self.save(&state);
    }

    /// 工作區改名：記的縮放搬到新的名字。
    pub fn renamed(&self, old: &str, new: &str) {
        let mut state = (self.host.load_state)();
        if let Some(zoom) = state.get_mut(STATE_KEY).and_then(Json::as_object_mut)
            && let Some(v) = zoom.remove(old)
        {
            zoom.insert(new.into(), v);
            self.save(&state);
        }
        let mut now = self.workspace.borrow_mut();
        if *now == old {
            *now = new.into();
        }
    }

    /// 工作區刪掉了：記的縮放一起拿掉（以後同名的從頭來）。
    pub fn forget(&self, key: &str) {
        let mut state = (self.host.load_state)();
        let gone = state
            .get_mut(STATE_KEY)
            .and_then(Json::as_object_mut)
            .and_then(|zoom| zoom.remove(key));
        if gone.is_some() {
            self.save(&state);
        }
    }

    /// 焦點在三區裡（放大、縮小照這個決定是文字大小還是時間軸）。
    #[must_use]
    pub fn focused(&self) -> bool {
        (self.host.focus)().is_some()
    }

    /// 「檢視 ▸ 文字大小」的三項。
    pub fn run(&self, id: &str) {
        let a = (self.host.focus)().unwrap_or(Area::Table);
        let now = self.scales.get()[a as usize];
        self.set(
            a,
            match id {
                "view.textSize.in" => now + RANGE.2,
                "view.textSize.out" => now - RANGE.2,
                _ => 100,
            },
        );
    }

    /// Ctrl＋滾輪（`notches`：滾了幾格，往上是正的；可以不滿一格）。
    pub fn wheel(&self, a: Area, notches: f64) {
        let mut acc = self.wheel.get();
        acc[a as usize] += notches;
        let steps = acc[a as usize].trunc();
        acc[a as usize] -= steps;
        self.wheel.set(acc);
        if steps != 0.0 {
            self.set(a, self.scales.get()[a as usize] + steps as i64 * RANGE.2);
        }
    }

    /// 狀態列那一欄點一下：那一區回到 100%。
    pub fn reset_shown(&self) {
        self.set(self.shown.get(), 100);
    }

    fn set(&self, a: Area, percent: i64) {
        let percent = percent.clamp(RANGE.0, RANGE.1);
        self.shown.set(a);
        let mut s = self.scales.get();
        let n = percent.to_string();
        if s[a as usize] == percent {
            (self.host.status)(&crate::tf(
                "ViewPrefs",
                "{0}已經是 {1}%。",
                &[&title(a), &n],
            ));
            return;
        }
        s[a as usize] = percent;
        self.scales.set(s);
        (self.host.apply)(a, percent as f32 / 100.0);
        let mut state = (self.host.load_state)();
        store(&mut state, &self.workspace.borrow(), &s);
        let msg = label(a, percent);
        println!("文字大小：{msg}");
        match (self.host.save_state)(&state) {
            Ok(()) => (self.host.status)(&crate::tf("ViewPrefs", "{0} {1}%", &[&title(a), &n])),
            Err(code) => {
                (self.host.status)(&crate::tf("ViewPrefs", "設定未能儲存（{0}）。", &[&code]))
            }
        }
    }

    /// 狀態列那一欄：（字, 是不是 100%）。焦點換到另一區時跟著換。
    pub fn status(&self) -> (String, bool) {
        if let Some(a) = (self.host.focus)() {
            self.shown.set(a);
        }
        let a = self.shown.get();
        let p = self.scales.get()[a as usize];
        (label(a, p), p == 100)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// （縮放, 介面狀態, 有焦點的那一區）
    type Fake = (Rc<Zoom>, Rc<RefCell<State>>, Rc<Cell<Option<Area>>>);

    fn fake() -> Fake {
        let state: Rc<RefCell<State>> = Rc::default();
        let focus: Rc<Cell<Option<Area>>> = Rc::default();
        let (s1, s2, f) = (state.clone(), state.clone(), focus.clone());
        let z = Zoom::new(
            Host {
                focus: Rc::new(move || f.get()),
                apply: Rc::new(|_, _| {}),
                load_state: Rc::new(move || s1.borrow().clone()),
                save_state: Rc::new(move |x| {
                    *s2.borrow_mut() = x.clone();
                    Ok(())
                }),
                status: Rc::new(|_| {}),
            },
            100,
            "tap",
        );
        (z, state, focus)
    }

    #[test]
    fn each_area_keeps_its_own_scale_and_each_workspace_too() {
        let (z, state, focus) = fake();
        z.run("view.textSize.in");
        focus.set(Some(Area::Text));
        z.run("view.textSize.out");
        assert_eq!(z.scales.get(), [110, 90, 100]);
        // 另一個工作區：還沒記過＝100
        z.use_workspace("proof");
        assert_eq!(z.scales.get(), [100, 100, 100]);
        focus.set(Some(Area::Translation));
        z.run("view.textSize.in");
        z.use_workspace("tap");
        assert_eq!(z.scales.get(), [110, 90, 100]);
        assert_eq!(stored(&state.borrow(), "proof", 100), [100, 100, 110]);
        // 其他鍵照留
        state.borrow_mut().insert("other".into(), Json::Bool(true));
        z.run("view.textSize.reset");
        z.run("view.textSize.in");
        assert_eq!(state.borrow().get("other"), Some(&Json::Bool(true)));
    }

    #[test]
    fn a_saved_or_renamed_workspace_keeps_its_scale_and_a_deleted_one_is_forgotten() {
        let (z, state, _) = fake();
        z.run("view.textSize.in");
        z.run("view.textSize.in");
        // 另存：字不會跳回 100%
        z.saved_as("mine");
        z.use_workspace("mine");
        assert_eq!(z.scales.get()[0], 120);
        z.renamed("mine", "yours");
        z.use_workspace("yours");
        assert_eq!(z.scales.get()[0], 120);
        assert_eq!(stored(&state.borrow(), "mine", 100), [100, 100, 100]);
        z.forget("yours");
        z.use_workspace("tap");
        assert_eq!(z.scales.get()[0], 120);
        z.use_workspace("yours");
        assert_eq!(z.scales.get()[0], 100);
    }

    #[test]
    fn the_scale_stays_in_range_and_small_wheel_steps_add_up() {
        let (z, _, _) = fake();
        for _ in 0..30 {
            z.wheel(Area::Table, 1.0);
        }
        assert_eq!(z.scales.get()[0], RANGE.1);
        for _ in 0..40 {
            z.wheel(Area::Table, -1.0);
        }
        assert_eq!(z.scales.get()[0], RANGE.0);
        z.reset_shown();
        assert_eq!(z.scales.get()[0], 100);
        // 觸控板一次只送四分之一格
        for _ in 0..3 {
            z.wheel(Area::Translation, 0.25);
        }
        assert_eq!(z.scales.get()[2], 100);
        z.wheel(Area::Translation, 0.25);
        assert_eq!(z.scales.get()[2], 110);
    }

    #[test]
    fn unreadable_state_falls_back_to_the_start_value() {
        let state: State = serde_json::from_str(
            r#"{"zoom": {"tap": {"table": 500, "text": "x", "translation": 80}}}"#,
        )
        .unwrap();
        assert_eq!(stored(&state, "tap", 120), [120, 120, 80]);
        assert_eq!(stored(&State::new(), "tap", 100), [100, 100, 100]);
    }
}
