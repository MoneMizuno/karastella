//! 遊戲手把打點（docs/design/quick-tap.md §3）：有哪些按鍵、哪些動作、哪顆做哪件事，以及長按與按住重複。
//!
//! 平台無關、不碰時鐘：讀手把在 `karastella-shell` 的 `gamepad`（Windows 的 XInput），Android 的鍵碼由介面那一層對成
//! 這裡的 [`Pad`]；兩個編輯器與手機共用同一套預設與規則。蓋章的時刻由讀手把的那一層記下來，這裡只決定做什麼。

use std::collections::BTreeMap;
use std::time::Instant;

/// 手把的按鍵（XInput 的印字）。扳機與搖桿是類比的，由讀手把的那一層換成「按下／放開」。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pad {
    A,
    B,
    X,
    Y,
    /// 左肩、右肩
    Lb,
    Rb,
    /// 左扳機、右扳機
    Lt,
    Rt,
    Start,
    /// Back／View／Select
    Back,
    /// 十字鍵
    Up,
    Down,
    Left,
    Right,
    /// 按下左搖桿、右搖桿
    Ls,
    Rs,
    StickUp,
    StickDown,
    StickLeft,
    StickRight,
    RightStickUp,
    RightStickDown,
    RightStickLeft,
    RightStickRight,
}

/// 按鍵怎麼寫給人看（方向由介面配上「十字鍵」「左搖桿」這種字）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// 照手把上的印字
    Printed(&'static str),
    /// 十字鍵的方向
    Dpad(&'static str),
    /// 左搖桿的方向
    LeftStick(&'static str),
    /// 右搖桿的方向
    RightStick(&'static str),
    /// 按下左搖桿、右搖桿
    LeftClick,
    RightClick,
}

impl Pad {
    /// 全部的按鍵；順序就是「手把按鍵」對話框寫好幾顆時的順序。
    pub const ALL: [Pad; 24] = [
        Pad::Lb,
        Pad::Rb,
        Pad::A,
        Pad::B,
        Pad::X,
        Pad::Y,
        Pad::Lt,
        Pad::Rt,
        Pad::Start,
        Pad::Back,
        Pad::Up,
        Pad::Down,
        Pad::Left,
        Pad::Right,
        Pad::Ls,
        Pad::Rs,
        Pad::StickUp,
        Pad::StickDown,
        Pad::StickLeft,
        Pad::StickRight,
        Pad::RightStickUp,
        Pad::RightStickDown,
        Pad::RightStickLeft,
        Pad::RightStickRight,
    ];

    /// 設定檔裡的名稱（settings §8.8 `tap.gamepad_keys`），也是讀手把那一層回報的名稱。
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Pad::A => "A",
            Pad::B => "B",
            Pad::X => "X",
            Pad::Y => "Y",
            Pad::Lb => "LB",
            Pad::Rb => "RB",
            Pad::Lt => "LT",
            Pad::Rt => "RT",
            Pad::Start => "Start",
            Pad::Back => "Back",
            Pad::Up => "Up",
            Pad::Down => "Down",
            Pad::Left => "Left",
            Pad::Right => "Right",
            Pad::Ls => "LS",
            Pad::Rs => "RS",
            Pad::StickUp => "LeftStickUp",
            Pad::StickDown => "LeftStickDown",
            Pad::StickLeft => "LeftStickLeft",
            Pad::StickRight => "LeftStickRight",
            Pad::RightStickUp => "RightStickUp",
            Pad::RightStickDown => "RightStickDown",
            Pad::RightStickLeft => "RightStickLeft",
            Pad::RightStickRight => "RightStickRight",
        }
    }

    /// [`Pad::id`] 的反向；不分大小寫。
    #[must_use]
    pub fn from_id(id: &str) -> Option<Pad> {
        Pad::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(id))
    }

    #[must_use]
    pub fn shown(self) -> Shown {
        match self {
            Pad::Up => Shown::Dpad("↑"),
            Pad::Down => Shown::Dpad("↓"),
            Pad::Left => Shown::Dpad("←"),
            Pad::Right => Shown::Dpad("→"),
            Pad::StickUp => Shown::LeftStick("↑"),
            Pad::StickDown => Shown::LeftStick("↓"),
            Pad::StickLeft => Shown::LeftStick("←"),
            Pad::StickRight => Shown::LeftStick("→"),
            Pad::RightStickUp => Shown::RightStick("↑"),
            Pad::RightStickDown => Shown::RightStick("↓"),
            Pad::RightStickLeft => Shown::RightStick("←"),
            Pad::RightStickRight => Shown::RightStick("→"),
            Pad::Ls => Shown::LeftClick,
            Pad::Rs => Shown::RightClick,
            p => Shown::Printed(p.id()),
        }
    }
}

/// 打點模式與快速打點裡，手把做得到的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    /// 蓋章（按下的瞬間；好幾顆輪流打快歌）
    Stamp,
    Undo,
    PlayPause,
    /// 游標移到上一行／下一行（不蓋章）
    PrevLine,
    NextLine,
    /// 游標往前／往後一站
    StepBack,
    StepForward,
    /// 倒退／前進（步距照設定）
    SeekBack,
    SeekForward,
    /// 循環這一行（tap-flow §2.4）
    LoopLine,
    /// 換打點對象（行頭 → 逐字 → 讀音 → 假名 → 行頭）
    CycleTarget,
    SpeedDown,
    SpeedUp,
    /// 結束（長按，避免誤觸）
    Exit,
}

impl Action {
    /// 全部的動作；順序就是「手把按鍵」對話框的順序。
    pub const ALL: [Action; 14] = [
        Action::Stamp,
        Action::Undo,
        Action::PlayPause,
        Action::PrevLine,
        Action::NextLine,
        Action::StepBack,
        Action::StepForward,
        Action::SeekBack,
        Action::SeekForward,
        Action::LoopLine,
        Action::CycleTarget,
        Action::SpeedDown,
        Action::SpeedUp,
        Action::Exit,
    ];

    /// 設定檔裡的名稱（settings §8.8 `tap.gamepad_keys` 的鍵）。
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Action::Stamp => "stamp",
            Action::Undo => "undo",
            Action::PlayPause => "play_pause",
            Action::PrevLine => "prev_line",
            Action::NextLine => "next_line",
            Action::StepBack => "step_back",
            Action::StepForward => "step_forward",
            Action::SeekBack => "seek_back",
            Action::SeekForward => "seek_forward",
            Action::LoopLine => "loop_line",
            Action::CycleTarget => "cycle_target",
            Action::SpeedDown => "speed_down",
            Action::SpeedUp => "speed_up",
            Action::Exit => "exit",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }

    /// 按住不放時一直做：移行、移站、倒退前進。蓋章、復原這種一次一下。
    fn repeats(self) -> bool {
        matches!(
            self,
            Action::PrevLine
                | Action::NextLine
                | Action::StepBack
                | Action::StepForward
                | Action::SeekBack
                | Action::SeekForward
        )
    }

    /// 預設的按鍵（quick-tap §3）。
    fn default_keys(self) -> &'static [Pad] {
        match self {
            // 左右肩鍵輪流打，A 單手也能打
            Action::Stamp => &[Pad::Lb, Pad::Rb, Pad::A],
            Action::Undo => &[Pad::B],
            Action::PlayPause => &[Pad::Start],
            Action::PrevLine => &[Pad::Up],
            Action::NextLine => &[Pad::Down],
            Action::StepBack => &[Pad::Left],
            Action::StepForward => &[Pad::Right],
            Action::SeekBack => &[Pad::Lt],
            Action::SeekForward => &[Pad::Rt],
            Action::LoopLine => &[Pad::Y],
            Action::CycleTarget => &[Pad::X],
            Action::SpeedDown => &[Pad::StickLeft],
            Action::SpeedUp => &[Pad::StickRight],
            Action::Exit => &[Pad::Back],
        }
    }
}

/// 每個動作用哪幾顆按鍵（空的＝不指派）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadMap(BTreeMap<Action, Vec<Pad>>);

impl Default for PadMap {
    fn default() -> Self {
        PadMap(
            Action::ALL
                .into_iter()
                .map(|a| (a, a.default_keys().to_vec()))
                .collect(),
        )
    }
}

impl PadMap {
    /// 預設加上你改過的（設定檔只存改過的；認不得的動作、按鍵略過）。改過的動作用了預設給別的動作的按鍵時，
    /// 那一顆歸改過的那個。
    #[must_use]
    pub fn with_changes<'a, K>(changes: impl IntoIterator<Item = (&'a str, K)>) -> PadMap
    where
        K: IntoIterator<Item = String>,
    {
        let mut map = PadMap::default();
        let mut changed: BTreeMap<Action, Vec<Pad>> = BTreeMap::new();
        for (a, keys) in changes {
            if let Some(a) = Action::from_id(a) {
                changed.insert(a, tidy(keys.into_iter().filter_map(|k| Pad::from_id(&k))));
            }
        }
        for (a, keys) in &mut map.0 {
            match changed.get(a) {
                Some(c) => *keys = c.clone(),
                None => keys.retain(|k| !changed.values().any(|c| c.contains(k))),
            }
        }
        map
    }

    /// 和預設不同的（存進設定檔的就是這些）。
    #[must_use]
    pub fn changes(&self) -> Vec<(Action, Vec<Pad>)> {
        let base = PadMap::default();
        self.0
            .iter()
            .filter(|(a, k)| base.0.get(a) != Some(k))
            .map(|(a, k)| (*a, k.clone()))
            .collect()
    }

    /// 這個動作用哪幾顆。
    #[must_use]
    pub fn keys(&self, a: Action) -> &[Pad] {
        self.0.get(&a).map_or(&[], Vec::as_slice)
    }

    /// 換這個動作的按鍵（重複的只留一顆）。
    pub fn set(&mut self, a: Action, keys: impl IntoIterator<Item = Pad>) {
        self.0.insert(a, tidy(keys));
    }

    /// 還原成預設的按鍵。
    pub fn reset(&mut self, a: Action) {
        self.0.insert(a, a.default_keys().to_vec());
    }

    /// 和預設一樣。
    #[must_use]
    pub fn is_default(&self, a: Action) -> bool {
        self.keys(a) == a.default_keys()
    }

    /// 這一顆做什麼；兩個動作都用同一顆時照順序，前面的算。
    #[must_use]
    pub fn action(&self, p: Pad) -> Option<Action> {
        Action::ALL.into_iter().find(|a| self.keys(*a).contains(&p))
    }

    /// 同一顆按鍵給了兩個以上的動作：（按鍵, 哪些動作）。
    #[must_use]
    pub fn conflicts(&self) -> Vec<(Pad, Vec<Action>)> {
        Pad::ALL
            .into_iter()
            .filter_map(|p| {
                let who: Vec<Action> = Action::ALL
                    .into_iter()
                    .filter(|a| self.keys(*a).contains(&p))
                    .collect();
                (who.len() > 1).then_some((p, who))
            })
            .collect()
    }
}

/// 照 [`Pad::ALL`] 的順序、不重複。
fn tidy(keys: impl IntoIterator<Item = Pad>) -> Vec<Pad> {
    let got: Vec<Pad> = keys.into_iter().collect();
    Pad::ALL.into_iter().filter(|p| got.contains(p)).collect()
}

/// 「結束」要按住多久（毫秒；quick-tap §3：長按 1 秒，避免誤觸）。
pub const EXIT_HOLD_MS: i64 = 1000;
/// 按住移動、倒退前進：多久之後開始重複、每次隔多久（毫秒）。
pub const REPEAT_FIRST_MS: i64 = 400;
pub const REPEAT_MS: i64 = 120;

/// 按下與放開 → 要做的動作。蓋章與其他動作在**按下**時就發，不等放開；「結束」按住 [`EXIT_HOLD_MS`] 才發一次。
#[derive(Clone, Debug, Default)]
pub struct PadInput {
    map: PadMap,
    /// 按著的「結束」：（按鍵, 按下的時刻, 已經發過）
    exit: Option<(Pad, i64, bool)>,
    /// 按著會重複的：（按鍵, 動作, 下一次的時刻）；後按的取代先按的
    repeat: Option<(Pad, Action, i64)>,
}

impl PadInput {
    #[must_use]
    pub fn new(map: PadMap) -> PadInput {
        PadInput {
            map,
            ..PadInput::default()
        }
    }

    #[must_use]
    pub fn map(&self) -> &PadMap {
        &self.map
    }

    /// 換對應（按著的當作放開）。
    pub fn set_map(&mut self, map: PadMap) {
        self.map = map;
        self.reset();
    }

    /// 按著的當作放開（手把拔掉、換到別的程式）。
    pub fn reset(&mut self) {
        self.exit = None;
        self.repeat = None;
    }

    /// 按下（`now_ms`：事件的時刻）。系統自動重複的按下由呼叫端濾掉、改叫 [`PadInput::tick`]。
    pub fn down(&mut self, p: Pad, now_ms: i64) -> Option<Action> {
        let a = self.map.action(p)?;
        if a == Action::Exit {
            self.exit = Some((p, now_ms, false));
            return None;
        }
        if a.repeats() {
            self.repeat = Some((p, a, now_ms + REPEAT_FIRST_MS));
        }
        Some(a)
    }

    /// 放開：長按還沒到就放開＝什麼都不做。
    pub fn up(&mut self, p: Pad) {
        if self.exit.is_some_and(|(k, _, _)| k == p) {
            self.exit = None;
        }
        if self.repeat.is_some_and(|(k, _, _)| k == p) {
            self.repeat = None;
        }
    }

    /// 定時叫：按住的「結束」到時間就發一次；按住的移動每隔一段時間再發一次。
    pub fn tick(&mut self, now_ms: i64) -> Option<Action> {
        if let Some((k, t, false)) = self.exit
            && now_ms - t >= EXIT_HOLD_MS
        {
            self.exit = Some((k, t, true));
            return Some(Action::Exit);
        }
        let (k, a, due) = self.repeat?;
        if now_ms < due {
            return None;
        }
        // 很久才叫一次時只做一下，不補做中間的
        self.repeat = Some((k, a, (due + REPEAT_MS).max(now_ms)));
        Some(a)
    }
}

/// 排著等畫面處理的一件事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub what: What,
    /// 按下（或時間到）的時刻：蓋章照這一刻聽到的位置算，畫面晚一點才處理也不影響
    pub at: Instant,
    /// 哪一種手把（廠商與產品編號；延遲校正照它記）；問不到時是空的
    pub pad: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Act(Action),
    /// 錄製按鍵中（手把按鍵的對話框）：按了哪一顆
    Button(Pad),
    /// 接上了（裝置的名稱；問不到時是空的）
    Connected(String),
    Gone,
}

/// 讀手把的執行緒回報的事 → 要做的事，排著等畫面的執行緒取走。各函式回「有沒有新的事」（要不要喚醒畫面）。
#[derive(Debug, Default)]
pub struct PadQueue {
    input: PadInput,
    capture: bool,
    todo: Vec<Todo>,
    /// 接著的：第幾支 → （編號, 名稱）。同型號的兩支編號相同，所以照第幾支記
    pads: BTreeMap<u32, (String, String)>,
    /// 最後按的是哪一支（長按、重複算它的）
    last: String,
    /// 時間的起點（[`PadInput`] 用毫秒）
    start: Option<Instant>,
}

/// 最多排幾件（畫面卡住很久時不一直長大）。
const TODO_MAX: usize = 4096;

impl PadQueue {
    #[must_use]
    pub fn new(map: PadMap) -> PadQueue {
        PadQueue {
            input: PadInput::new(map),
            ..PadQueue::default()
        }
    }

    fn ms(&mut self, at: Instant) -> i64 {
        let start = *self.start.get_or_insert(at);
        i64::try_from(at.saturating_duration_since(start).as_millis()).unwrap_or(i64::MAX)
    }

    fn push(&mut self, what: What, at: Instant, pad: String) -> bool {
        let room = self.todo.len() < TODO_MAX;
        if room {
            self.todo.push(Todo { what, at, pad });
        }
        room
    }

    /// 第 `slot` 支的一顆按下或放開；`name`：按鍵的名稱（[`Pad::id`]），認不得的不管。
    pub fn button(&mut self, slot: u32, name: &str, down: bool, at: Instant) -> bool {
        let Some(p) = Pad::from_id(name) else {
            return false;
        };
        let pad = self
            .pads
            .get(&slot)
            .map_or_else(String::new, |p| p.0.clone());
        if self.capture {
            return down && self.push(What::Button(p), at, pad);
        }
        if !down {
            self.input.up(p);
            return false;
        }
        self.last.clone_from(&pad);
        let ms = self.ms(at);
        match self.input.down(p, ms) {
            Some(a) => self.push(What::Act(a), at, pad),
            None => false,
        }
    }

    /// 每一輪叫一次：長按、按住重複。
    pub fn tick(&mut self, at: Instant) -> bool {
        let ms = self.ms(at);
        match self.input.tick(ms) {
            Some(a) => {
                let pad = self.last.clone();
                self.push(What::Act(a), at, pad)
            }
            None => false,
        }
    }

    /// 按著的當作放開（換到別的程式、不讀了）。
    pub fn lost(&mut self) {
        self.input.reset();
    }

    pub fn connected(&mut self, slot: u32, id: String, name: String) -> bool {
        self.pads.insert(slot, (id.clone(), name.clone()));
        self.push(What::Connected(name), Instant::now(), id)
    }

    pub fn gone(&mut self, slot: u32) -> bool {
        self.input.reset();
        let id = self.pads.remove(&slot).unwrap_or_default().0;
        self.push(What::Gone, Instant::now(), id)
    }

    /// 接著的手把（編號, 名稱），照第幾支的順序。
    #[must_use]
    pub fn pads(&self) -> Vec<(String, String)> {
        self.pads.values().cloned().collect()
    }

    /// 重新開始讀：排著的、接著的都清掉（接著的會重新報一次）。
    pub fn restart(&mut self) {
        self.todo.clear();
        self.pads.clear();
        self.input.reset();
    }

    /// 取走排著的（依序）。
    pub fn take(&mut self) -> Vec<Todo> {
        std::mem::take(&mut self.todo)
    }

    /// 換對應（設定改了）。
    pub fn set_map(&mut self, map: PadMap) {
        self.input.set_map(map);
    }

    /// 錄製按鍵：開著時只回報按了哪一顆，不做動作。
    pub fn set_capture(&mut self, on: bool) {
        self.capture = on;
        self.input.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(v: &[(&str, &[&str])]) -> PadMap {
        PadMap::with_changes(v.iter().map(|(a, k)| {
            (
                *a,
                k.iter().map(|x| (*x).to_string()).collect::<Vec<String>>(),
            )
        }))
    }

    #[test]
    fn both_shoulders_and_a_stamp_on_press() {
        let mut p = PadInput::default();
        for (k, t) in [(Pad::Lb, 0), (Pad::Rb, 5), (Pad::A, 10), (Pad::Lb, 15)] {
            assert_eq!(p.down(k, t), Some(Action::Stamp), "重疊按下也各算一下");
        }
        assert_eq!(p.tick(5_000), None, "按住不放不再蓋");
        assert_eq!(p.down(Pad::B, 10), Some(Action::Undo));
        assert_eq!(p.down(Pad::Ls, 10), None, "沒指派的按鍵");
    }

    #[test]
    fn exit_needs_a_long_press_and_fires_once() {
        let mut p = PadInput::default();
        assert_eq!(p.down(Pad::Back, 1_000), None);
        assert_eq!(p.tick(1_500), None);
        p.up(Pad::Back);
        assert_eq!(p.tick(2_500), None, "放開了＝不結束");
        assert_eq!(p.down(Pad::Back, 3_000), None);
        assert_eq!(p.tick(3_999), None);
        assert_eq!(p.tick(4_000), Some(Action::Exit));
        assert_eq!(p.tick(4_100), None, "只發一次");
    }

    #[test]
    fn holding_a_direction_repeats_until_released() {
        let mut p = PadInput::default();
        assert_eq!(p.down(Pad::Down, 0), Some(Action::NextLine));
        assert_eq!(p.tick(399), None);
        assert_eq!(p.tick(400), Some(Action::NextLine));
        assert_eq!(p.tick(500), None);
        assert_eq!(p.tick(520), Some(Action::NextLine));
        assert_eq!(p.tick(3_000), Some(Action::NextLine));
        assert_eq!(p.tick(3_001), Some(Action::NextLine));
        assert_eq!(p.tick(3_002), None, "停頓很久之後不一次補做");
        p.up(Pad::Down);
        assert_eq!(p.tick(9_000), None);
        p.down(Pad::Rt, 10_000);
        p.reset();
        assert_eq!(p.tick(20_000), None, "手把拔掉＝放開");
    }

    #[test]
    fn every_action_has_a_default_button_and_nothing_collides() {
        let m = PadMap::default();
        for a in Action::ALL {
            assert!(!m.keys(a).is_empty(), "{a:?} 沒有預設鍵");
            assert_eq!(Action::from_id(a.id()), Some(a));
            assert!(m.is_default(a));
        }
        assert!(m.conflicts().is_empty() && m.changes().is_empty());
        for p in Pad::ALL {
            assert_eq!(Pad::from_id(p.id()), Some(p));
            assert_eq!(Pad::from_id(&p.id().to_lowercase()), Some(p));
        }
    }

    #[test]
    fn only_what_changed_is_kept_and_wins_over_the_defaults() {
        let mut m = PadMap::default();
        m.set(Action::Undo, [Pad::X, Pad::B, Pad::X]);
        assert_eq!(m.keys(Action::Undo), [Pad::B, Pad::X]);
        assert_eq!(
            m.conflicts(),
            [(Pad::X, vec![Action::Undo, Action::CycleTarget])]
        );
        m.set(Action::CycleTarget, []);
        assert!(m.conflicts().is_empty());
        let kept: Vec<(&str, Vec<String>)> = m
            .changes()
            .iter()
            .map(|(a, k)| (a.id(), k.iter().map(|p| p.id().to_string()).collect()))
            .collect();
        assert_eq!(kept.len(), 2, "只存改過的");
        assert_eq!(PadMap::with_changes(kept), m);

        // 手改的設定檔只寫了一項、又用了預設給別人的按鍵：那一顆歸寫的那一項
        let m = changes(&[
            ("undo", &["LB", "沒有這顆"]),
            ("play_pause", &[]),
            ("沒有", &["A"]),
        ]);
        assert_eq!(m.keys(Action::Undo), [Pad::Lb]);
        assert_eq!(m.keys(Action::Stamp), [Pad::Rb, Pad::A]);
        assert_eq!(m.keys(Action::PlayPause), [], "空的＝不指派");
        assert_eq!(m.action(Pad::Lb), Some(Action::Undo));
        assert!(m.conflicts().is_empty());
        let mut m = m;
        m.reset(Action::Undo);
        assert!(m.is_default(Action::Undo));
    }

    /// 兩支同型號（編號相同）的手把：拔掉一支，另一支還在。重新開始讀時清掉，等平台層再報一次。
    #[test]
    fn two_pads_of_the_same_model_are_told_apart() {
        let mut q = PadQueue::default();
        let xbox = || ("045e:0b13".to_string(), "Xbox".to_string());
        for slot in [0, 2] {
            let (id, name) = xbox();
            q.connected(slot, id, name);
        }
        assert_eq!(q.pads(), [xbox(), xbox()]);
        q.gone(0);
        assert_eq!(q.pads(), [xbox()], "另一支還接著");
        q.button(2, "A", true, Instant::now());
        assert_eq!(q.take().last().map(|t| t.pad.clone()), Some(xbox().0));
        q.restart();
        assert!(q.pads().is_empty() && q.take().is_empty());
    }

    #[test]
    fn the_queue_keeps_the_time_and_which_pad() {
        use std::time::Duration;
        let mut q = PadQueue::default();
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        assert!(q.connected(0, "045e:0b13".into(), "Test".into()));
        assert!(q.button(0, "LB", true, at(5)));
        assert!(!q.button(0, "LB", false, at(40)), "放開不用喚醒畫面");
        assert!(!q.button(0, "沒有這顆", true, at(41)));
        assert!(!q.button(0, "Back", true, at(100)));
        assert!(!q.tick(at(900)) && q.tick(at(1_101)));
        let got = q.take();
        assert_eq!(got[0].what, What::Connected("Test".into()));
        let rest: Vec<_> = got[1..]
            .iter()
            .map(|x| (x.what.clone(), x.at, x.pad.as_str()))
            .collect();
        assert_eq!(
            rest,
            [
                (What::Act(Action::Stamp), at(5), "045e:0b13"),
                (What::Act(Action::Exit), at(1_101), "045e:0b13")
            ]
        );
        assert!(q.take().is_empty());
        // 錄製中只回報按了哪一顆；按住、放開都沒有動作
        q.set_capture(true);
        assert!(q.button(0, "Back", true, at(2_000)));
        assert!(!q.button(0, "Back", false, at(2_100)) && !q.tick(at(9_000)));
        assert_eq!(q.take()[0].what, What::Button(Pad::Back));
        // 拔掉、換到別的程式：按著的當作放開
        q.set_capture(false);
        q.button(0, "Down", true, at(10_000));
        q.lost();
        assert!(!q.tick(at(20_000)));
        assert!(q.gone(0));
    }

    #[test]
    fn a_new_map_lets_go_of_what_was_held() {
        let mut p = PadInput::default();
        p.down(Pad::Back, 0);
        p.set_map(PadMap::default());
        assert_eq!(p.tick(5_000), None);
        assert_eq!(p.map().keys(Action::Exit), [Pad::Back]);
    }
}
