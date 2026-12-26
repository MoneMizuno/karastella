//! Studio Rust 版的打點模式狀態（tap-flow §1、§2.1、§2.4、§2.5、§2.6；Qt 版 `apps/karastella_studio/tapping.py` 的
//! `Tapping` 與 `transport.py` 的循環目前行）。只做決定、不碰畫面與播放器：呼叫端把事件（進出、播放狀態改變、跳轉、
//! 繞回、時間到）交進來，照回傳的動作做。時間：播放器時鐘的奈秒（`now_ns`）與歌曲的有效時間毫秒。
//!
//! - 狀態：關閉／待命（開著、沒在播放）／打點中（開著、在播放）／擱置中（焦點離開打點面）。待命與打點中**只由
//!   播放狀態改變**切換（不管從哪裡開始或停止播放）。
//! - 停止播放後的寬限：校正量的絕對值＋300 ms；這段期間遲到的按鍵照停止前聽到的位置蓋、游標前進。
//! - 跳轉（點時間尺、回到開頭、拖播放頭）：沒在播放時游標馬上移到新位置之後的第一站；播放中等聽到新位置、再過寬限
//!   時間才移；這段期間你自己移了游標就不移（蓋章造成的前進不算你移的）。
//! - 循環目前行（L）：範圍在按 L 時決定——行頭往前預捲、行尾（沒有就下一行開始、曲尾）加寬限；播放中而播放頭不在
//!   範圍裡才跳到 A、游標回到那一行的第一站；沒在播放時只設定範圍。繞回時游標還在那一行（或在終點）才回第一站。
//! - 預捲：在待命用「播放／暫停」開始時往前退；最後動的是播放頭就從播放頭退，否則從游標那一站退（核心算基準）。
//!   「停止」回到起點之後的下一次播放不再預捲（起點已含預捲）。

use karastella_core::edit::selection::Selection;
use karastella_core::edit::session::TapTarget;
use karastella_core::ir::Id;

/// 寬限時間裡固定的那一段（tap-flow §2.4：校正量的絕對值＋300 ms）。
pub const GRACE_EXTRA_MS: i64 = 300;
/// 預捲的預設（`tap.preroll_s`，tap-flow §2.5）。
pub const PREROLL_DEFAULT_MS: i64 = 2_000;

/// 打點模式中還作用的指令面指令（studio-ui §4.4「照常可用」）：播放與循環、速度、微調、單組平移、整段平移、換對象、
/// 移動打點游標、複製時間。其他的單鍵指令停用，以免誤觸（特殊貼上另外當成打點貼上，PV-471）。
#[must_use]
pub fn usable(id: &str) -> bool {
    const HEADS: [&str; 5] = [
        "play.",
        "tag.nudge.",
        "tag.groupShift.",
        "tag.target.",
        "view.timeline.scroll.",
    ];
    const ALSO: [&str; 8] = [
        "tag.prevUnit",
        "tag.nextUnit",
        "tag.prevLine",
        "tag.nextLine",
        "tag.firstLine",
        "tag.lastLine",
        "tag.shift",
        "edit.copyTimes",
    ];
    // 作用在選取範圍上的播放：打點中沒有選取範圍
    const NOT: [&str; 3] = ["play.selection", "play.toSelection", "play.loop.selection"];
    !NOT.contains(&id) && (HEADS.iter().any(|h| id.starts_with(h)) || ALSO.contains(&id))
}

/// 打點中選單上也停用的指令（同 Qt 版）：改字、剪下與貼上、改選取範圍、均分。單鍵另照 [`usable`]；
/// 行、切分、讀音、整理工具這些由各模組自己的條件停用。
pub const MENU_OFF: [&str; 10] = [
    "edit.cut",
    "edit.delete",
    "edit.paste",
    "edit.pasteTimes",
    "edit.replace",
    "edit.selectAll",
    "edit.selectLine",
    "lyric.editLine",
    "lyric.reading.toggleDisplay",
    "tag.distribute",
];

/// 打點模式的狀態（tap-flow §1.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Standby,
    Live,
    Suspended,
}

/// 進不了打點模式的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refuse {
    /// 沒有音訊（未載入、遺失、載入失敗；tap-flow §1.2）
    NoAudio,
}

/// 最後動的是誰（預捲的基準，tap-flow §2.5 第 1 條）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Cursor,
    Playhead,
}

/// 循環的範圍：循環目前行（按 L 時決定）、A-B 循環、循環選取範圍。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopLine {
    /// 循環目前行的那一行（軌, 行）；A-B 循環與循環選取範圍沒有（繞回時游標不跳，同 Qt 版 `loop_line = None`）
    pub line: Option<(Id, Id)>,
    /// 那一行的有效開始（游標回第一站用它當目標：A 含預捲，照「之後的第一站」會落到上一行）
    pub start_ms: i64,
    pub a_ms: i64,
    pub b_ms: i64,
}

/// 跳轉後等著移游標。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pending {
    target_ms: f64,
    due_ns: u64,
    /// 循環目前行的繞回：游標還在這一行（或在終點）才移
    line: Option<(Id, Id)>,
    /// 一般跳轉：跳的時候的選取；之後你自己移了（和這個不同、而且不是蓋章造成的）就不移
    sel: Selection,
}

/// 呼叫端要做的事。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// 打點游標移到這個時間之後的第一站（核心 `Session::tap_after`）
    MoveAfter(f64),
}

/// 打點模式的狀態物件。
#[derive(Clone, Debug)]
pub struct Tap {
    pub state: State,
    /// 停止播放後的寬限期限（播放器時鐘的奈秒）
    live_until: Option<u64>,
    pending: Option<Pending>,
    pub last_moved: Moved,
    /// 這個輸出裝置的校正量（奈秒，通常是負的）
    pub calib_ns: i64,
    /// 預捲（毫秒）
    pub preroll_ms: i64,
    pub loop_line: Option<LoopLine>,
    /// 只設了 A 點、還沒有 B 點（播放 ▸ 循環 ▸ 設定 A 點；Qt 版 `loop_a`）
    pub loop_a: Option<i64>,
    /// 循環啟用中（「播放 ▸ 循環 ▸ 啟用」＼；範圍留著，關掉再開照原範圍）
    pub loop_on: bool,
    /// 上一次播放是從「停止回到起點」開始的：這次不再預捲（SP-1）
    from_stop: bool,
    /// 蓋章讓游標前進之後的選取（跳轉後判斷「你自己移了游標」時不算它）
    stamped_sel: Option<Selection>,
    /// 這次進打點模式之後最後蓋下去的時間（毫秒；預覽停在這裡）
    last_stamp: Option<f64>,
    /// 上次用的打點對象：再進打點模式時從它開始（第一次是行頭；Qt 版 `target`）
    pub target: TapTarget,
}

impl Default for Tap {
    fn default() -> Self {
        Self {
            state: State::Off,
            live_until: None,
            pending: None,
            last_moved: Moved::Cursor,
            calib_ns: 0,
            preroll_ms: PREROLL_DEFAULT_MS,
            loop_line: None,
            loop_a: None,
            loop_on: false,
            from_stop: false,
            stamped_sel: None,
            last_stamp: None,
            target: TapTarget::Line,
        }
    }
}

impl Tap {
    /// 寬限時間（奈秒）。
    #[must_use]
    pub fn grace_ns(&self) -> u64 {
        (GRACE_EXTRA_MS as u64) * 1_000_000 + self.calib_ns.unsigned_abs()
    }

    /// 寬限時間（毫秒；循環的 B 加在歌曲時間上）。
    #[must_use]
    pub fn grace_ms(&self) -> i64 {
        GRACE_EXTRA_MS + (self.calib_ns.unsigned_abs() / 1_000_000) as i64
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.state != State::Off
    }

    /// 打點鍵有沒有作用（待命與打點中）。
    #[must_use]
    pub fn keys_on(&self) -> bool {
        matches!(self.state, State::Standby | State::Live)
    }

    /// 打點中（播放中，或停止之後的寬限時間還沒過完）：吃重的工作延後（tap-flow §1.2；Qt 版 `Tapping.busy`）。待命時照常做。
    #[must_use]
    pub fn busy(&self) -> bool {
        self.state == State::Live || self.live_until.is_some()
    }

    /// 蓋章用的寬限期限。
    #[must_use]
    pub fn live_until(&self) -> Option<u64> {
        self.live_until
    }

    /// 進入（Ctrl+T）。沒有音訊時不進入（tap-flow §1.2）。
    pub fn enter(&mut self, has_audio: bool, playing: bool) -> Result<(), Refuse> {
        if !has_audio {
            return Err(Refuse::NoAudio);
        }
        self.state = if playing { State::Live } else { State::Standby };
        self.live_until = None;
        self.pending = None;
        self.last_moved = Moved::Cursor;
        self.stamped_sel = None;
        self.last_stamp = None;
        Ok(())
    }

    /// 離開（Esc、Ctrl+T、開別的檔、換音訊）。循環的範圍不在這裡清（打點模式外也能循環）。
    pub fn exit(&mut self) {
        self.state = State::Off;
        self.live_until = None;
        self.pending = None;
        self.stamped_sel = None;
    }

    /// 播放狀態改變（任何來源）。停止時記下寬限期限。
    pub fn playing_changed(&mut self, playing: bool, now_ns: u64) {
        match (self.state, playing) {
            (State::Off | State::Suspended, _) => {}
            (_, true) => {
                self.state = State::Live;
                self.live_until = None;
            }
            (State::Live, false) => {
                self.state = State::Standby;
                self.live_until = Some(now_ns + self.grace_ns());
            }
            (State::Standby, false) => {}
        }
    }

    /// 焦點改變：`on_surface`＝新焦點在歌詞表或時間軸（選單、右鍵選單、下拉清單不要叫這個）。
    pub fn focus(&mut self, on_surface: bool, playing: bool) {
        match (self.state, on_surface) {
            (State::Suspended, true) => {
                self.state = if playing { State::Live } else { State::Standby };
            }
            (State::Standby | State::Live, false) => {
                self.state = State::Suspended;
                self.live_until = None;
                self.pending = None;
            }
            _ => {}
        }
    }

    /// 播放頭跳轉了。`moves_cursor`：點時間尺、回到開頭、拖播放頭是 true；倒退／前進、停止回到起點、預捲是
    /// false（只算「動了播放頭」，tap-flow §1.2、§2.1）。`heard_ns`：播放器回報「從這一刻開始聽到新位置」。
    /// 要移游標時排進佇列，由 [`Self::tick`] 回傳：沒在播放時下一次就移；播放中等聽到新位置、再過寬限時間。
    pub fn jumped(
        &mut self,
        target_ms: f64,
        moves_cursor: bool,
        playing: bool,
        now_ns: u64,
        heard_ns: Option<u64>,
        sel: Selection,
    ) {
        self.last_moved = Moved::Playhead;
        if !self.active() || !moves_cursor {
            return;
        }
        let due_ns = if playing {
            heard_ns.unwrap_or(now_ns).max(now_ns) + self.grace_ns()
        } else {
            now_ns
        };
        self.pending = Some(Pending {
            target_ms,
            due_ns,
            line: None,
            sel,
        });
        self.stamped_sel = None;
    }

    /// 循環目前行繞回（播放器的 Wrapped 事件）：等寬限時間過後，游標還在那一行才回到那一行的第一站。
    pub fn wrapped(&mut self, now_ns: u64, heard_ns: Option<u64>, sel: Selection) {
        self.last_moved = Moved::Playhead;
        let Some(l) = self.loop_line else { return };
        let Some(line) = l.line else { return };
        if !self.active() {
            return;
        }
        self.pending = Some(Pending {
            target_ms: l.start_ms as f64,
            due_ns: heard_ns.unwrap_or(now_ns).max(now_ns) + self.grace_ns(),
            line: Some(line),
            sel,
        });
    }

    /// 你移動了游標（方向鍵、點選、換對象）：跳轉後不再自動移（循環的繞回照「還在不在那一行」判斷）。
    pub fn cursor_moved(&mut self) {
        if self.pending.is_some_and(|p| p.line.is_none()) {
            self.pending = None;
        }
        self.last_moved = Moved::Cursor;
        self.stamped_sel = None;
    }

    /// 蓋了一下（蓋下去的是 `ms`）：游標照核心前進到 `after`。跳轉後等著的一般移動照樣做（蓋章造成的前進不算你移的）。
    pub fn stamped(&mut self, after: Selection, ms: f64) {
        self.last_moved = Moved::Cursor;
        self.stamped_sel = Some(after);
        self.last_stamp = Some(ms);
    }

    /// 打點中（播放中）預覽要停在哪一刻：不照時間掃，每蓋一下才前進；唱到新的一行（行頭 `line_ms`）時停在那一行的開始
    /// （studio-ui §1.8、PV-4；Qt 版 preview.refresh 的 `_following_taps`）。不在打點中時 None＝照播放位置。
    #[must_use]
    pub fn preview_at(&self, pos_ms: f64, line_ms: Option<f64>) -> Option<f64> {
        if self.state != State::Live {
            return None;
        }
        let Some(line) = line_ms else {
            return Some(pos_ms);
        };
        Some(self.last_stamp.filter(|s| *s >= line).unwrap_or(line))
    }

    /// 定時呼叫：寬限過了就清寬限期限；跳轉後等著的時間到了就回傳要做的事。`sel`：現在的選取；
    /// `at_end`：游標在終點。
    pub fn tick(&mut self, now_ns: u64, sel: Selection, at_end: bool) -> Option<Action> {
        if self.live_until.is_some_and(|d| now_ns > d) {
            self.live_until = None;
        }
        let p = self.pending?;
        if now_ns < p.due_ns {
            return None;
        }
        self.pending = None;
        if !self.active() {
            return None;
        }
        let ok = match p.line {
            Some(line) => at_end || sel.line == Some(line),
            None => sel == p.sel || self.stamped_sel == Some(sel),
        };
        self.stamped_sel = None;
        ok.then_some(Action::MoveAfter(p.target_ms))
    }

    /// 停止（回到起點）：下一次播放不再預捲。
    pub fn stopped_to_start(&mut self) {
        self.from_stop = true;
        self.last_moved = Moved::Playhead;
    }

    /// 在待命用「播放／暫停」開始播放時的起點（tap-flow §2.5）；不預捲時 None（照常從播放頭播）。
    /// `cursor_base`：游標那一站的預捲基準（核心 `Session::tap_preroll_base`）；`playhead`：播放頭；
    /// `loop_ab`：循環啟用時的 A、B。
    pub fn preroll_start(
        &mut self,
        cursor_base: Option<f64>,
        playhead: f64,
        loop_ab: Option<(f64, f64)>,
    ) -> Option<f64> {
        if self.state != State::Standby {
            return None;
        }
        if std::mem::take(&mut self.from_stop) {
            return None;
        }
        let base = match self.last_moved {
            Moved::Playhead => playhead,
            Moved::Cursor => cursor_base.unwrap_or(playhead),
        };
        let mut start = (base - self.preroll_ms as f64).max(0.0);
        if let Some((a, b)) = loop_ab.filter(|_| self.loop_on)
            && !(a <= start && start <= b)
        {
            start = a;
        }
        Some(start)
    }

    /// 循環目前行的範圍（tap-flow §2.4）：A＝開始往前預捲；B＝結束（沒有就到曲尾）＋寬限，不超過曲尾。
    /// 沒有可以循環的長度時 None。
    #[must_use]
    pub fn loop_range(&self, start: i64, end: Option<i64>, duration_ms: i64) -> Option<(i64, i64)> {
        let a = (start - self.preroll_ms).max(0);
        let b = match end {
            Some(e) => (e + self.grace_ms()).min(duration_ms),
            None => duration_ms,
        };
        (b > a).then_some((a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 打點中預覽停在最後蓋下去的地方；唱到新的一行時停在那一行的開始；沒在播放、第一行之前照播放位置。
    #[test]
    fn the_preview_waits_for_each_stamp() {
        let mut t = Tap::default();
        assert_eq!(t.preview_at(1_000.0, Some(500.0)), None, "不在打點模式");
        t.enter(true, true).expect("進得去");
        assert_eq!(t.preview_at(100.0, None), Some(100.0), "第一行之前");
        assert_eq!(t.preview_at(1_000.0, Some(500.0)), Some(500.0), "還沒蓋");
        t.stamped(Selection::default(), 900.0);
        assert_eq!(t.preview_at(1_400.0, Some(500.0)), Some(900.0));
        assert_eq!(
            t.preview_at(2_100.0, Some(2_000.0)),
            Some(2_000.0),
            "換到下一行，還沒蓋"
        );
        t.playing_changed(false, 0);
        assert_eq!(t.preview_at(2_100.0, Some(2_000.0)), None, "停下來照播放頭");
        t.exit();
        t.enter(true, true).expect("進得去");
        assert_eq!(
            t.preview_at(1_400.0, Some(500.0)),
            Some(500.0),
            "上一次蓋的不算"
        );
    }

    /// 打點中停用的單鍵和正式版一樣（`tapping.TAP_BLOCKED`＋各面板在打點中關掉的）；其餘照常可用。
    #[test]
    fn commands_usable_while_tapping() {
        for id in [
            "tag.clear",
            "tag.setToPlayhead",
            "tag.setTime",
            "tag.distribute",
            "tag.extend.left",
            "play.selection",
            "play.toSelection",
            "play.loop.selection",
            "lyric.insertLine.above",
            "lyric.insertLine.below",
            "lyric.splitLine",
            "lyric.joinLine",
            "lyric.editLine",
            "lyric.seg.merge",
            "lyric.seg.mergePrev",
            "lyric.seg.split",
            "lyric.reading.toggleDisplay",
            "edit.selectAll",
            "edit.cut",
            "edit.copy",
            "edit.paste",
            "edit.delete",
            "edit.pasteTimes",
        ] {
            assert!(!usable(id), "{id} 在打點中要停用");
        }
        for id in [
            "play.stop",
            "play.back",
            "play.home",
            "play.loop.line",
            "play.loop.enable",
            "play.speed.slower",
            "tag.nudge.plus10",
            "tag.groupShift.minus50",
            "tag.shift",
            "tag.target.stake",
            "tag.nextLine",
            "tag.lastLine",
        ] {
            assert!(usable(id), "{id} 在打點中照常可用");
        }
        // 選單上停用的，單鍵也停用
        assert!(MENU_OFF.iter().all(|id| !usable(id)));
        // 快捷鍵表上的每一個都分得出來（新增的單鍵預設是停用）
        let n = crate::studio_menus::SHORTCUTS
            .iter()
            .filter(|(id, scope, _)| *scope == crate::studio_menus::Scope::Surface && usable(id))
            .count();
        assert_eq!(
            n, 43,
            "指令面的快捷鍵裡，打點中可用的有幾個變了：先看是不是該可用"
        );
    }
    use karastella_core::edit::selection::Station;

    const MS: u64 = 1_000_000;

    fn id(n: u32) -> Id {
        Id::new(n).expect("1 以上")
    }

    fn at(t: u32, l: u32, k: usize) -> Selection {
        Selection::at(id(t), id(l), Station::Unit(k))
    }

    #[test]
    fn enter_needs_audio_and_state_follows_playback() {
        let mut t = Tap::default();
        assert_eq!(t.enter(false, false), Err(Refuse::NoAudio));
        assert_eq!(t.state, State::Off);
        t.enter(true, false).unwrap();
        assert_eq!(t.state, State::Standby);
        assert!(t.keys_on());
        t.playing_changed(true, 0);
        assert_eq!(t.state, State::Live);
        // 停止：寬限＝300 ms＋校正量的絕對值
        t.calib_ns = -42 * MS as i64;
        t.playing_changed(false, 10 * MS);
        assert_eq!(t.state, State::Standby);
        assert_eq!(t.live_until(), Some(10 * MS + 342 * MS));
        // 寬限內又播放：清掉期限
        t.playing_changed(true, 20 * MS);
        assert_eq!(t.live_until(), None);
        // 寬限過了才清
        t.playing_changed(false, 100 * MS);
        assert!(t.tick(200 * MS, at(1, 1, 0), false).is_none());
        assert!(t.live_until().is_some());
        t.tick(500 * MS, at(1, 1, 0), false);
        assert_eq!(t.live_until(), None);
    }

    #[test]
    fn focus_suspends_and_comes_back() {
        let mut t = Tap::default();
        t.enter(true, true).unwrap();
        t.focus(false, true);
        assert_eq!(t.state, State::Suspended);
        assert!(!t.keys_on());
        // 擱置中播放狀態改變不切
        t.playing_changed(false, 0);
        assert_eq!(t.state, State::Suspended);
        t.focus(true, false);
        assert_eq!(t.state, State::Standby);
    }

    #[test]
    fn jump_moves_cursor_now_when_paused_and_after_grace_when_playing() {
        let mut t = Tap::default();
        t.enter(true, false).unwrap();
        let s = at(1, 1, 3);
        t.jumped(5_000.0, true, false, 0, None, s);
        assert_eq!(t.tick(0, s, false), Some(Action::MoveAfter(5_000.0)));
        // 倒退不移游標
        t.jumped(1_000.0, false, false, 0, None, s);
        assert_eq!(t.tick(0, s, false), None);
        // 播放中：等聽到新位置（50 ms 後）再過寬限 300 ms
        t.playing_changed(true, 0);
        t.jumped(8_000.0, true, true, 0, Some(50 * MS), s);
        assert_eq!(t.tick(300 * MS, s, false), None);
        assert_eq!(t.tick(351 * MS, s, false), Some(Action::MoveAfter(8_000.0)));
    }

    #[test]
    fn your_own_move_cancels_but_a_stamp_does_not() {
        let mut t = Tap::default();
        t.enter(true, true).unwrap();
        let s = at(1, 1, 3);
        // 你自己移了游標：不移
        t.jumped(8_000.0, true, true, 0, None, s);
        t.cursor_moved();
        assert_eq!(t.tick(400 * MS, at(1, 1, 4), false), None);
        // 寬限內遲到的鍵蓋了一下、游標前進：照樣移到新位置（QS-1）
        t.jumped(8_000.0, true, true, 0, None, s);
        let after = at(1, 1, 4);
        t.stamped(after, 0.0);
        assert_eq!(
            t.tick(400 * MS, after, false),
            Some(Action::MoveAfter(8_000.0))
        );
    }

    #[test]
    fn loop_wrap_returns_to_the_line_only_if_still_there() {
        let mut t = Tap::default();
        t.enter(true, true).unwrap();
        t.loop_line = Some(LoopLine {
            line: Some((id(1), id(7))),
            start_ms: 12_000,
            a_ms: 10_000,
            b_ms: 15_300,
        });
        t.wrapped(0, None, at(1, 7, 2));
        assert_eq!(
            t.tick(300 * MS, at(1, 7, 2), false),
            Some(Action::MoveAfter(12_000.0))
        );
        // 游標已移到下一行：不動
        t.wrapped(0, None, at(1, 7, 2));
        t.cursor_moved();
        assert_eq!(t.tick(300 * MS, at(1, 8, 0), false), None);
        // 在終點：回來
        t.wrapped(0, None, at(1, 7, 2));
        assert_eq!(
            t.tick(300 * MS, at(1, 7, 2), true),
            Some(Action::MoveAfter(12_000.0))
        );
    }

    #[test]
    fn a_b_loop_wrap_leaves_the_cursor() {
        let mut t = Tap::default();
        t.enter(true, true).unwrap();
        t.loop_line = Some(LoopLine {
            line: None,
            start_ms: 10_000,
            a_ms: 10_000,
            b_ms: 15_300,
        });
        t.wrapped(0, None, at(1, 7, 2));
        assert_eq!(t.tick(300 * MS, at(1, 7, 2), false), None);
    }

    #[test]
    fn loop_range_like_tap_flow() {
        let mut t = Tap {
            calib_ns: -73 * MS as i64,
            ..Tap::default()
        };
        // 行 0.5～1.5 秒：A＝0（不早於曲首）、B＝1.5＋0.3＋0.073
        assert_eq!(t.loop_range(500, Some(1_500), 6_000), Some((0, 1_873)));
        // 沒有結束：到曲尾
        assert_eq!(t.loop_range(3_000, None, 6_000), Some((1_000, 6_000)));
        // 預捲 0 秒
        t.preroll_ms = 0;
        assert_eq!(t.loop_range(3_000, Some(3_000), 3_000), None);
    }

    #[test]
    fn preroll_from_cursor_or_playhead_and_not_after_stop() {
        let mut t = Tap::default();
        t.enter(true, false).unwrap();
        // 游標那一站 12 秒：從 10 秒播
        assert_eq!(
            t.preroll_start(Some(12_000.0), 30_000.0, None),
            Some(10_000.0)
        );
        // 最後動的是播放頭：從播放頭退
        t.jumped(30_000.0, true, false, 0, None, at(1, 1, 0));
        assert_eq!(
            t.preroll_start(Some(12_000.0), 30_000.0, None),
            Some(28_000.0)
        );
        // 循環啟用、起點在範圍外：從 A（關掉時不限制）
        assert_eq!(
            t.preroll_start(Some(12_000.0), 30_000.0, Some((5_000.0, 9_000.0))),
            Some(28_000.0)
        );
        t.loop_on = true;
        assert_eq!(
            t.preroll_start(Some(12_000.0), 30_000.0, Some((5_000.0, 9_000.0))),
            Some(5_000.0)
        );
        // 停止回到起點之後：不再預捲（只這一次）
        t.stopped_to_start();
        assert_eq!(t.preroll_start(None, 28_000.0, None), None);
        assert_eq!(t.preroll_start(None, 28_000.0, None), Some(26_000.0));
        // 打點中、關閉時不預捲
        t.playing_changed(true, 0);
        assert_eq!(t.preroll_start(None, 0.0, None), None);
    }
}
