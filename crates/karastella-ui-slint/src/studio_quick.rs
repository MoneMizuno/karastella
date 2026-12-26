//! 編輯器的快速打點（全螢幕；docs/design/quick-tap.md §1、§2.1；Qt 版 `quicktap.py`）與遊戲手把（§3；Qt 版 `gamepad.py`）。
//!
//! - 畫面是 ui/tapping.slint 的 `TapPanel`（和平板的打點頁同一份），蓋住整個主視窗；歌詞、打點規則、指令都是編輯器的那一份。
//! - 鍵盤焦點留在歌詞表（打點面），打點鍵、方向鍵照打點模式走；按鈕送編輯器的指令。
//! - 手把：平台層的執行緒讀、核心的 `pad` 決定做什麼，連同按下的時刻排進佇列，再叫醒畫面的執行緒取走。打點模式開著、
//!   手把按鍵與手把校正的對話框開著時才讀。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::Session;
use karastella_core::pad::{Action, Pad, PadInput, PadMap, Shown};
use karastella_core::settings::{Layer, Value};
use karastella_view::tapview;
use slint::ComponentHandle;

use crate::studio_shortcuts::SurfaceKeys;
use crate::{StudioContext, StudioQuick, StudioWindow, THints, TapCtx};

/// 快速打點的指令。
pub const ID: &str = "tag.quickTap";
/// 速度按鈕輪替的幾檔（和平板相同）。
const SPEEDS: [(&str, f64); 3] = [
    ("play.speed.100", 1.0),
    ("play.speed.075", 0.75),
    ("play.speed.050", 0.5),
];
/// 打點對象的指令（順序同畫面上的按鈕）。
const TARGETS: [&str; 4] = [
    "tag.target.line",
    "tag.target.word",
    "tag.target.reading",
    "tag.target.kana",
];

/// 對開著的文件做一件事；沒有開檔時回 false。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 開著時做得到的指令。其他的不作用，免得在看不見的編輯器上開東西：選單列收起來了，它的快捷鍵照樣攔得到。
#[must_use]
pub fn allowed(id: &str) -> bool {
    crate::studio_shortcuts::QUICK.contains(&id)
        || TARGETS.contains(&id)
        || ["play.", "tag.nudge."].iter().any(|h| id.starts_with(h))
        || matches!(
            id,
            "tag.prevUnit"
                | "tag.nextUnit"
                | "tag.prevLine"
                | "tag.nextLine"
                | "tag.firstLine"
                | "tag.lastLine"
                | "tag.stamp"
                | "edit.pasteTimes"
        )
}

/// 主程式給的。
pub struct Host {
    pub ui: slint::Weak<StudioWindow>,
    pub with_session: WithSession,
    pub tap: Rc<RefCell<crate::studio_tap::Tap>>,
    /// 進出打點模式（進不去時自己說明）
    pub toggle_tap: Rc<dyn Fn(bool)>,
    /// 執行一個指令（和選單同一條路）
    pub command: Rc<dyn Fn(&str)>,
    /// 移打點游標到這一站（不蓋章）
    pub go_to: Rc<dyn Fn(Selection)>,
    /// 蓋章：手把按下的時刻、手把的校正量比鍵盤多多少（毫秒）
    pub stamp_at: Rc<dyn Fn(Instant, f64)>,
    /// 播放頭與全長（毫秒）；沒有音檔時 None
    pub position: Rc<dyn Fn() -> Option<(f64, i64)>>,
    pub rate: Rc<dyn Fn() -> f64>,
    /// 正在循環目前行
    pub looping: Rc<dyn Fn() -> bool>,
    /// 內容改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 目前的快捷鍵
    pub keys: Rc<RefCell<SurfaceKeys>>,
    /// 目前的設定（重讀設定檔）
    pub settings: Rc<dyn Fn() -> Option<Layer>>,
    /// 頂列的名稱：音檔或歌詞檔的主檔名
    pub title: Rc<dyn Fn() -> String>,
    /// 手把沒有作用的時候：有對話框擋著、開著選單
    pub blocked: Rc<dyn Fn() -> bool>,
    /// 主視窗的代號（HWND；還沒建立時 0）：它在前景時手把才作用，上面開著檔案對話框時不算
    pub window: Rc<dyn Fn() -> isize>,
    /// 開手把的延遲校正（§3.2）
    pub calibrate_pad: Rc<dyn Fn()>,
}

fn t(s: &str) -> String {
    crate::tc("QuickTap", "", s)
}

/// 打點的手把按鍵交給開著的對話框（延遲校正、手把按鍵）：（按鍵, 時刻, 手把的編號）。
pub type Grab = Rc<dyn Fn(Pad, Instant, &str)>;

/// 有沒有接上、按鍵、校正量變了時叫的。
type Told = Rc<dyn Fn()>;

/// 看著手把（[`Quick::watch`]）：放掉就不看了。
pub struct Watch {
    quick: Rc<Quick>,
    id: u64,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.quick.watchers.borrow_mut().retain(|w| w.0 != self.id);
        self.quick.sync_pads();
    }
}

pub struct Quick {
    host: Host,
    on: Cell<bool>,
    /// 進入之前打點模式是不是本來就開著、視窗是不是本來就全螢幕
    was_tapping: Cell<bool>,
    was_full: Cell<bool>,
    size: Cell<(f32, f32)>,
    clock: RefCell<String>,
    /// 「這一行重來」之前游標在哪、清完那時文件的版本：緊接著復原時游標回到那裡
    restart: RefCell<Option<(Selection, u64)>>,
    /// 最後一次用的是手把
    with_pad: Cell<bool>,
    pads: pads::Link,
    map: RefCell<PadMap>,
    enabled: Cell<bool>,
    offsets: RefCell<BTreeMap<String, f64>>,
    grab: RefCell<Option<Grab>>,
    /// 誰在看有沒有接上：（編號, 有變時叫的）
    watchers: RefCell<Vec<(u64, Told)>>,
    next_watch: Cell<u64>,
    /// 從畫面的按鍵事件進來的手把（Android）：按著哪一顆、從哪一刻起算
    input: RefCell<PadInput>,
    start: Instant,
}

impl Quick {
    #[must_use]
    pub fn new(host: Host) -> Rc<Quick> {
        let me = Rc::new(Quick {
            host,
            on: Cell::new(false),
            was_tapping: Cell::new(false),
            was_full: Cell::new(false),
            size: Cell::new((1280.0, 800.0)),
            clock: RefCell::default(),
            restart: RefCell::new(None),
            with_pad: Cell::new(false),
            pads: pads::Link::default(),
            map: RefCell::default(),
            enabled: Cell::new(true),
            offsets: RefCell::default(),
            grab: RefCell::new(None),
            watchers: RefCell::default(),
            next_watch: Cell::new(0),
            input: RefCell::default(),
            start: Instant::now(),
        });
        me.attach();
        me.reload();
        me
    }

    fn attach(self: &Rc<Self>) {
        let Some(ui) = self.host.ui.upgrade() else {
            return;
        };
        let g = ui.global::<StudioQuick>();
        let me = Rc::downgrade(self);
        g.on_act(move |id| {
            if let Some(q) = me.upgrade() {
                q.act(&id);
            }
        });
        let me = Rc::downgrade(self);
        g.on_unit(move |line, unit| {
            if let (Some(q), Ok(line)) = (me.upgrade(), usize::try_from(line)) {
                q.unit(line, unit);
            }
        });
        let me = Rc::downgrade(self);
        g.on_relayout(move |w, h| {
            if let Some(q) = me.upgrade() {
                q.size.set((w, h));
                q.refresh();
            }
        });
        // 右鍵選單（S27）
        let w = ui.as_weak();
        ui.global::<TapCtx>().on_open(move |p| {
            if let Some(ui) = w.upgrade().filter(|ui| ui.global::<StudioQuick>().get_on()) {
                let area = ui
                    .global::<StudioContext>()
                    .invoke_prepare("S27".into(), -1, -1, 0.0);
                ui.invoke_show_ctx(area, p);
            }
        });
        let me = Rc::downgrade(self);
        self.pads.listen(Rc::new(move || {
            if let Some(q) = me.upgrade() {
                q.drain();
            }
        }));
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.on.get()
    }

    // ── 進出 ──

    pub fn toggle(&self) {
        if self.on.get() {
            self.exit();
        } else {
            self.enter();
        }
    }

    pub fn enter(&self) {
        let tapping = self.host.tap.borrow().active();
        self.was_tapping.set(tapping);
        if !tapping {
            (self.host.toggle_tap)(true);
        }
        if !self.host.tap.borrow().active() {
            // 沒有音檔、沒有可以打的行：狀態列已經說明
            return;
        }
        let Some(ui) = self.host.ui.upgrade() else {
            return;
        };
        let win = ui.window();
        self.was_full.set(win.is_fullscreen());
        self.on.set(true);
        self.hints();
        let g = ui.global::<StudioQuick>();
        g.set_title((self.host.title)().into());
        g.set_on(true);
        if !cfg!(target_os = "android") {
            win.set_fullscreen(true);
        }
        self.clock.borrow_mut().clear();
        self.tick();
        self.refresh();
        ui.invoke_focus_table();
        println!("快速打點：開");
    }

    pub fn exit(&self) {
        if !self.on.replace(false) {
            return;
        }
        if let Some(ui) = self.host.ui.upgrade() {
            ui.global::<StudioQuick>().set_on(false);
            if !cfg!(target_os = "android") {
                ui.window().set_fullscreen(self.was_full.get());
            }
            ui.invoke_focus_table();
        }
        if !self.was_tapping.get() && self.host.tap.borrow().active() {
            (self.host.toggle_tap)(false);
        }
        println!("快速打點：關");
    }

    // ── 顯示 ──

    /// 文件、游標、視窗大小變了：重排歌詞帶。
    pub fn refresh(&self) {
        if !self.on.get() {
            return;
        }
        let Some(ui) = self.host.ui.upgrade() else {
            return;
        };
        let mut lines = Vec::new();
        let mut target = 0;
        (self.host.with_session)(&mut |s| {
            lines = tapview::lines(s).0;
            target = s
                .tap()
                .and_then(|t| crate::tapping::TARGETS.iter().position(|x| *x == t.target))
                .unwrap_or(0);
        });
        let g = ui.global::<StudioQuick>();
        g.set_target(i32::try_from(target).unwrap_or(0));
        show_lines(&g, lines, self.size.get());
    }

    /// 定時叫：時間、循環；打點模式被關掉（換了音檔、關了文件）時跟著收；手把要不要讀。
    pub fn tick(&self) {
        self.sync_pads();
        if !self.on.get() {
            return;
        }
        if !self.host.tap.borrow().active() {
            self.was_tapping.set(true);
            self.exit();
            return;
        }
        let Some(ui) = self.host.ui.upgrade() else {
            return;
        };
        let g = ui.global::<StudioQuick>();
        let text = (self.host.position)().map_or_else(String::new, |(now, all)| {
            tapview::clock_text(now as i64, all)
        });
        if *self.clock.borrow() != text {
            g.set_clock(text.as_str().into());
            *self.clock.borrow_mut() = text;
        }
        let looping = (self.host.looping)();
        if g.get_looping() != looping {
            g.set_looping(looping);
        }
    }

    /// 按鈕上寫的按鍵（鍵盤或手把，看最後一次用哪一種）與倒退前進的步距。快捷鍵、設定改了也叫一次。
    pub fn hints(&self) {
        let Some(ui) = self.host.ui.upgrade() else {
            return;
        };
        let g = ui.global::<StudioQuick>();
        let layer = (self.host.settings)();
        show_steps(&g, layer.as_ref());
        // 觸控裝置沒有鍵盤：不寫（接了手把時照寫手把的）
        let hints = if self.with_pad.get() {
            pad_hints(&self.map.borrow())
        } else if crate::window_stack::single() {
            THints::default()
        } else {
            key_hints(&self.host.keys.borrow())
        };
        g.set_hints(hints);
    }

    // ── 按鈕 ──

    fn act(&self, id: &str) {
        match id {
            "exit" => self.exit(),
            "speed" => {
                let now = (self.host.rate)();
                let i = SPEEDS.iter().position(|s| (s.1 - now).abs() < 1e-6);
                let next = SPEEDS[i.map_or(0, |i| (i + 1) % SPEEDS.len())].0;
                (self.host.command)(next);
            }
            // 已經在循環這一行：關掉
            "play.loop.line" if (self.host.looping)() => (self.host.command)("play.loop.enable"),
            // 正在用手把時校正的是手把；拔掉了（或這個平台讀不到）就校正鍵盤，不然按什麼都收不到
            "play.calibrate" if self.with_pad.get() && self.connected().is_some() => {
                (self.host.calibrate_pad)();
            }
            "edit.undo" => self.undo(),
            id => (self.host.command)(id),
        }
    }

    /// 復原；緊接在「這一行重來」之後時，游標回到按之前的位置（復原只還原內容，選取會停在清除的範圍尾）。
    fn undo(&self) {
        let mut rev = 0;
        (self.host.with_session)(&mut |s| rev = s.revision());
        let back = self
            .restart
            .take()
            .filter(|(_, at)| *at == rev)
            .map(|(sel, _)| sel);
        (self.host.command)("edit.undo");
        if let Some(sel) = back {
            (self.host.go_to)(sel);
        }
    }

    /// 點了第幾行第幾個單位；-2＝這一行重來。
    fn unit(&self, line: usize, unit: i32) {
        let mut at = None;
        (self.host.with_session)(&mut |s| at = tapview::line_at(s, line));
        let Some((track, id)) = at else { return };
        if let Ok(k) = usize::try_from(unit) {
            (self.host.go_to)(Selection::at(track, id, Station::Unit(k)));
            return;
        }
        let mut msg = String::new();
        (self.host.with_session)(&mut |s| {
            let before = s.selection();
            match tapview::restart_line(s, track, id) {
                Ok((_, cleared)) => {
                    if cleared {
                        *self.restart.borrow_mut() = Some((before, s.revision()));
                        msg = t("已清除這一行的時間（可復原）。");
                    } else {
                        msg = crate::tapping::hint_of(s);
                    }
                }
                Err(e) => msg = crate::tapping::refusal_text(&e),
            }
        });
        self.host.tap.borrow_mut().cursor_moved();
        (self.host.changed)();
        if let Some(ui) = self.host.ui.upgrade() {
            ui.set_status(msg.into());
        }
    }

    // ── 手把 ──

    /// 設定改了：用不用手把、按鍵、各種手把的校正量。
    pub fn reload(&self) {
        let layer = (self.host.settings)();
        let get = |k: &str| layer.as_ref().and_then(|l| l.get(&["tap", k])).cloned();
        self.enabled
            .set(!matches!(get("gamepad"), Some(Value::Bool(false))));
        *self.offsets.borrow_mut() = offsets_of(get("gamepad_calibration").as_ref());
        self.sync_pads();
        self.use_map(map_of(get("gamepad_keys").as_ref()));
    }

    /// 換按鍵的對應（馬上生效，不存）。
    pub fn use_map(&self, map: PadMap) {
        self.pads.set_map(map.clone());
        *self.map.borrow_mut() = map;
        self.hints();
        self.told();
    }

    #[must_use]
    pub fn map(&self) -> PadMap {
        self.map.borrow().clone()
    }

    /// 這一種手把的校正量比鍵盤多多少（毫秒）；沒有校正過時 None。
    #[must_use]
    pub fn delay_of(&self, pad: &str) -> Option<f64> {
        self.offsets.borrow().get(pad).copied()
    }

    /// 看有沒有接上（不做動作，期間一直讀手把）：接上、拔掉、設定改了時叫 `f`。
    pub fn watch(self: &Rc<Self>, f: Told) -> Watch {
        let id = self.next_watch.replace(self.next_watch.get() + 1);
        self.watchers.borrow_mut().push((id, f));
        self.sync_pads();
        Watch {
            quick: Rc::clone(self),
            id,
        }
    }

    fn told(&self) {
        let all: Vec<Told> = self.watchers.borrow().iter().map(|w| w.1.clone()).collect();
        for f in all {
            f();
        }
    }

    /// 對話框開著時由它收（只回報按了哪一顆、不做動作）；None＝放掉。
    pub fn set_grab(&self, g: Option<Grab>) {
        self.pads.set_capture(g.is_some());
        *self.grab.borrow_mut() = g;
        self.sync_pads();
    }

    /// 接著的第一支：（編號, 名稱）。正在讀的時候看執行緒回報的，否則問一次系統。
    #[must_use]
    pub fn connected(&self) -> Option<(String, String)> {
        self.pads().into_iter().next()
    }

    /// 接著的每一支（編號, 名稱）。
    #[must_use]
    pub fn pads(&self) -> Vec<(String, String)> {
        self.pads.connected()
    }

    /// 需要時才讀：打點模式開著、有對話框在收、有人在看有沒有接上。
    fn sync_pads(&self) {
        let want = self.grab.borrow().is_some()
            || !self.watchers.borrow().is_empty()
            || (self.enabled.get() && self.host.tap.borrow().active());
        // 對話框（延遲校正、手把按鍵）是另外的視窗：由它們收的時候，這個程式的哪一個視窗都算
        let window = if self.grab.borrow().is_some() {
            0
        } else {
            (self.host.window)()
        };
        self.pads.set_window(window);
        self.pads.set_active(want);
    }

    /// 測試指令（`studio --command`）：`gamepad.press:<按鍵>`、`gamepad.release:<按鍵>`（假的手把；用它的時候不讀真的）、
    /// `quick.act:<按鈕>`、`quick.unit:<第幾行>:<第幾個單位>`、`quick.dump`。看不懂時回 false。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(p) = cmd.strip_prefix("gamepad.press:") {
            return self.pads.press_fake(p, true);
        }
        if let Some(p) = cmd.strip_prefix("gamepad.release:") {
            return self.pads.press_fake(p, false);
        }
        let Some(ui) = self.host.ui.upgrade() else {
            return false;
        };
        let g = ui.global::<StudioQuick>();
        if let Some(id) = cmd.strip_prefix("quick.act:") {
            g.invoke_act(id.into());
            return true;
        }
        if let Some(at) = cmd.strip_prefix("quick.unit:") {
            let mut n = at.split(':').filter_map(|x| x.parse().ok());
            let (Some(line), Some(unit)) = (n.next(), n.next()) else {
                return false;
            };
            g.invoke_unit(line, unit);
            return true;
        }
        if cmd != "quick.dump" {
            return false;
        }
        use slint::Model;
        let h = g.get_hints();
        println!(
            "測試：快速打點 開 {}、第 {} 行、對象 {}、時間「{}」、循環 {}、手把 {}、說明「{}」",
            g.get_on(),
            g.get_current(),
            g.get_target(),
            g.get_clock(),
            g.get_looping(),
            self.connected().map_or_else(|| "—".into(), |p| p.1),
            ui.get_status(),
        );
        println!(
            "測試：快速打點 按鍵 {}",
            [
                &h.left, &h.right, &h.undo, &h.redo, &h.prev, &h.back, &h.play, &h.forward,
                &h.next, &h.r#loop, &h.speed, &h.end,
            ]
            .map(slint::SharedString::as_str)
            .join("｜")
        );
        for l in g.get_lines().iter() {
            let words: Vec<String> = l
                .units
                .iter()
                .map(|u| format!("{}{}", u.text, if u.cursor { "＊" } else { "" }))
                .collect();
            println!(
                "測試：快速打點 列 {}｜{}｜{}{}",
                l.look,
                l.no,
                l.text,
                words.join("／")
            );
        }
        true
    }

    fn drain(&self) {
        use karastella_core::pad::What;
        for x in self.pads.take() {
            match x.what {
                What::Act(a) => self.pad_act(a, x.at, &x.pad),
                What::Button(p) => {
                    let g = self.grab.borrow().clone();
                    if let Some(g) = g {
                        g(p, x.at, &x.pad);
                    }
                }
                What::Connected(_) | What::Gone => self.told(),
            }
        }
    }

    /// 畫面收到手把的按鍵（Android；電腦由讀手把的執行緒送）。回 true＝收下：打點時一律收下，不收的話系統把 B 當成返回。
    pub fn pad_key(&self, p: Pad, repeat: bool) -> bool {
        if !self.host.tap.borrow().active() {
            return false;
        }
        let at = Instant::now();
        let ms = i64::try_from(at.duration_since(self.start).as_millis()).unwrap_or(i64::MAX);
        let act = crate::quick_tap::press(&mut self.input.borrow_mut(), p, repeat, ms);
        if let Some(a) = act.filter(|_| self.enabled.get()) {
            self.pad_act(a, at, "");
        }
        true
    }

    fn pad_act(&self, a: Action, at: Instant, pad: &str) {
        if !self.host.tap.borrow().keys_on() || (self.host.blocked)() {
            return;
        }
        if a == Action::Stamp {
            // 第一個動作：蓋章（時刻在讀手把的執行緒上已經記好）
            let extra = self.offsets.borrow().get(pad).copied().unwrap_or(0.0);
            (self.host.stamp_at)(at, extra);
        }
        if !self.with_pad.replace(true) {
            self.hints();
        }
        let run = &self.host.command;
        match a {
            Action::Stamp => {}
            Action::Undo => self.undo(),
            Action::PlayPause => run("play.toggle"),
            Action::PrevLine => run("tag.prevLine"),
            Action::NextLine => run("tag.nextLine"),
            Action::StepBack => run("tag.prevUnit"),
            Action::StepForward => run("tag.nextUnit"),
            Action::SeekBack => run("play.back"),
            Action::SeekForward => run("play.forward"),
            Action::LoopLine => self.act("play.loop.line"),
            Action::CycleTarget => self.cycle_target(),
            Action::SpeedDown => run("play.speed.slower"),
            Action::SpeedUp => run("play.speed.faster"),
            Action::Exit if self.on.get() => self.exit(),
            Action::Exit => (self.host.toggle_tap)(false),
        }
    }

    /// 換下一個打點對象；這一行不能用的（假名行時間不獨立時的讀音行）跳過。
    fn cycle_target(&self) {
        let now = || {
            let mut i = 0;
            (self.host.with_session)(&mut |s| {
                i = s
                    .tap()
                    .and_then(|t| crate::tapping::TARGETS.iter().position(|x| *x == t.target))
                    .unwrap_or(0);
            });
            i
        };
        let before = now();
        for k in 1..TARGETS.len() {
            (self.host.command)(TARGETS[(before + k) % TARGETS.len()]);
            if now() != before {
                return;
            }
        }
    }

    /// 打點面收到鍵盤的按鍵：按鈕改寫鍵盤的按鍵。
    pub fn keyboard_used(&self) {
        if self.with_pad.replace(false) {
            self.hints();
        }
    }
}

/// 按鈕上寫的鍵盤按鍵。
fn key_hints(k: &SurfaceKeys) -> THints {
    let of = |id: &str| match k.first_key(id) {
        x if x == "—" => slint::SharedString::new(),
        x => x.into(),
    };
    let taps = &k.tap_names;
    let tap = |i: usize| -> slint::SharedString {
        taps.get(i)
            .or(taps.first())
            .cloned()
            .unwrap_or_default()
            .into()
    };
    THints {
        left: tap(0),
        right: tap(1),
        undo: of("edit.undo"),
        redo: of("edit.redo"),
        prev: "↑".into(),
        next: "↓".into(),
        back: of("play.back"),
        forward: of("play.forward"),
        play: "Space".into(),
        r#loop: of("play.loop.line"),
        speed: join(&of("play.speed.slower"), &of("play.speed.faster")),
        end: "Esc".into(),
    }
}

/// 按鈕上寫的手把按鍵。
fn pad_hints(m: &PadMap) -> THints {
    let of = |a: Action, i: usize| -> slint::SharedString {
        let keys = m.keys(a);
        keys.get(i)
            .or(keys.first())
            .map(|p| short_name(*p).into())
            .unwrap_or_default()
    };
    let (a, b) = (m.keys(Action::SpeedDown), m.keys(Action::SpeedUp));
    // 同一支搖桿的左右只寫搖桿的名稱
    let speed = match (a.first().map(|p| p.shown()), b.first().map(|p| p.shown())) {
        (Some(Shown::LeftStick(_)), Some(Shown::LeftStick(_))) => stick("左搖桿 {0}", ""),
        (Some(Shown::RightStick(_)), Some(Shown::RightStick(_))) => stick("右搖桿 {0}", ""),
        _ => join(&of(Action::SpeedDown, 0), &of(Action::SpeedUp, 0)).into(),
    };
    THints {
        left: of(Action::Stamp, 0),
        right: of(Action::Stamp, 1),
        undo: of(Action::Undo, 0),
        redo: slint::SharedString::new(),
        prev: of(Action::PrevLine, 0),
        next: of(Action::NextLine, 0),
        back: of(Action::SeekBack, 0),
        forward: of(Action::SeekForward, 0),
        play: of(Action::PlayPause, 0),
        r#loop: of(Action::LoopLine, 0),
        speed: speed.into(),
        end: of(Action::Exit, 0),
    }
}

/// 歌詞帶照畫面的大小重排。
fn show_lines(g: &StudioQuick, lines: Vec<tapview::LineView>, (w, h): (f32, f32)) {
    let (rows, band, current) = crate::tap_screen::band_data(lines, w, h);
    g.set_band(band);
    if let Some(new) = crate::tap_screen::update_lines(&g.get_lines(), rows) {
        g.set_lines(new);
    }
    g.set_current(current.map_or(-1, |i| i32::try_from(i).unwrap_or(-1)));
    g.set_seq(g.get_seq().wrapping_add(1));
}

/// 倒退、前進的按鈕寫實際的步距。
fn show_steps(g: &StudioQuick, layer: Option<&Layer>) {
    let step = crate::studio_audio::seek_step(layer, false, false, false) / 1000.0;
    let step = format!("{step}");
    g.set_back_text(crate::tf("Transport", "−{0} 秒", &[&step]).into());
    g.set_forward_text(crate::tf("Transport", "+{0} 秒", &[&step]).into());
}

/// 畫圖用的樣本（`cargo xtask ui-shots`）：編輯器開著快速打點、播放中；`pad`＝按鈕上寫手把的按鍵。不顯示。
#[must_use]
pub fn sample(song: Rc<crate::tapping::Tapper>, title: &str, pad: bool) -> Option<StudioWindow> {
    let ui = StudioWindow::new().ok()?;
    let g = ui.global::<StudioQuick>();
    g.set_title(title.into());
    g.set_clock(tapview::clock_text(42_310, 240_000).into());
    g.set_target(i32::try_from(song.target()).unwrap_or(0));
    show_steps(&g, None);
    g.set_hints(if pad {
        pad_hints(&PadMap::default())
    } else {
        let (assign, taps) = crate::studio_shortcuts::load(None);
        key_hints(&SurfaceKeys::new(&assign, &taps))
    });
    let t = ui.global::<crate::StudioTransport>();
    t.set_playing(true);
    t.set_speed_text("1.0×".into());
    ui.set_status(song.hint().into());
    let w = ui.as_weak();
    g.on_relayout(move |width, height| {
        if let Some(ui) = w.upgrade() {
            show_lines(&ui.global::<StudioQuick>(), song.view().0, (width, height));
        }
    });
    g.set_on(true);
    Some(ui)
}

fn join(a: &str, b: &str) -> slint::SharedString {
    [a, b]
        .iter()
        .filter(|x| !x.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
        .into()
}

fn stick(src: &str, dir: &str) -> String {
    crate::tf("Gamepad", src, &[dir]).trim().to_string()
}

/// 手把的名稱；問不到時寫「Xbox 相容手把」。
#[must_use]
pub fn pad_name(name: &str) -> String {
    if name.is_empty() {
        crate::tc("Gamepad", "", "Xbox 相容手把")
    } else {
        name.to_string()
    }
}

/// 一顆按鍵的名稱（手把按鍵的對話框）。
#[must_use]
pub fn key_name(p: Pad) -> String {
    match p.shown() {
        Shown::Printed(s) => s.to_string(),
        Shown::Dpad(d) => stick("十字鍵 {0}", d),
        Shown::LeftStick(d) => stick("左搖桿 {0}", d),
        Shown::RightStick(d) => stick("右搖桿 {0}", d),
        Shown::LeftClick => crate::tc("Gamepad", "", "按下左搖桿"),
        Shown::RightClick => crate::tc("Gamepad", "", "按下右搖桿"),
    }
}

/// 按鈕上的短寫法：十字鍵只寫方向。
fn short_name(p: Pad) -> String {
    match p.shown() {
        Shown::Dpad(d) => d.to_string(),
        _ => key_name(p),
    }
}

/// 設定檔的 `tap.gamepad_keys`（動作 → 按鍵的清單；只有改過的）→ 對應表。
#[must_use]
pub fn map_of(v: Option<&Value>) -> PadMap {
    let Some(Value::Table(table)) = v else {
        return PadMap::default();
    };
    PadMap::with_changes(table.iter().filter_map(|(a, keys)| {
        let Value::List(keys) = keys else { return None };
        let keys: Vec<String> = keys
            .iter()
            .filter_map(|k| match k {
                Value::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        Some((a.as_str(), keys))
    }))
}

/// 手把和鍵盤的延遲最多差多少（毫秒）。
const OFFSET_MAX: f64 = 5_000.0;

/// 設定檔的 `tap.gamepad_calibration` → 手把的編號 → 比鍵盤多多少（毫秒）。
#[must_use]
pub fn offsets_of(v: Option<&Value>) -> BTreeMap<String, f64> {
    let Some(Value::List(rows)) = v else {
        return BTreeMap::new();
    };
    rows.iter()
        .filter_map(|r| {
            let Value::Table(r) = r else { return None };
            let Some(Value::Str(pad)) = r.get("pad") else {
                return None;
            };
            let ms = match r.get("offset_ms")? {
                Value::Float(x) => *x,
                Value::Int(x) => *x as f64,
                _ => return None,
            };
            // 手改過的檔：離譜的值當作最大的差
            Some((pad.clone(), ms.clamp(-OFFSET_MAX, OFFSET_MAX)))
        })
        .collect()
}

/// 讀手把的執行緒 ↔ 畫面的執行緒。
#[cfg(windows)]
mod pads {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use karastella_core::pad::{PadMap, PadQueue, Todo};
    use karastella_shell::gamepad::{Gamepads, Signal};

    thread_local! {
        /// 有事可以取時叫誰（畫面的執行緒）
        static WAKE: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    }

    #[derive(Default)]
    pub struct Link {
        queue: Arc<Mutex<PadQueue>>,
        pads: RefCell<Option<Gamepads>>,
        active: Cell<bool>,
        window: Cell<isize>,
        /// 測試用的（[`Link::press_fake`]）
        fake: RefCell<Option<karastella_shell::gamepad::Fake>>,
    }

    fn lock(m: &Mutex<PadQueue>) -> MutexGuard<'_, PadQueue> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 平台層回報的一件事；有新的事時回 true。
    fn feed(q: &mut PadQueue, x: Signal) -> bool {
        match x {
            Signal::Button {
                slot,
                name,
                down,
                at,
            } => q.button(slot, name, down, at),
            Signal::Tick(at) => q.tick(at),
            Signal::Lost => {
                q.lost();
                false
            }
            Signal::Connected(i) => q.connected(i.slot, i.id, i.name),
            Signal::Gone(slot) => q.gone(slot),
        }
    }

    impl Link {
        pub fn listen(&self, wake: Rc<dyn Fn()>) {
            WAKE.with(|w| *w.borrow_mut() = Some(wake));
        }

        fn on_signal(&self) -> impl FnMut(Signal) + Send + 'static {
            let queue = Arc::clone(&self.queue);
            move |x| {
                if feed(&mut lock(&queue), x) {
                    let _ = slint::invoke_from_event_loop(|| {
                        let f = WAKE.with(|w| w.borrow().clone());
                        if let Some(f) = f {
                            f();
                        }
                    });
                }
            }
        }

        pub fn set_active(&self, on: bool) {
            if self.active.replace(on) == on {
                return;
            }
            let mut p = self.pads.borrow_mut();
            if on {
                lock(&self.queue).restart();
                if p.is_none() {
                    *p = Gamepads::start(self.on_signal());
                }
            } else {
                lock(&self.queue).take();
            }
            if let Some(p) = p.as_ref() {
                p.set_window(self.window.get());
                p.set_active(on);
            }
        }

        /// 只在這個視窗在前景時送按鍵；0＝這個程式的都可以。
        pub fn set_window(&self, window: isize) {
            if self.window.replace(window) != window
                && let Some(p) = self.pads.borrow().as_ref()
            {
                p.set_window(window);
            }
        }

        pub fn set_map(&self, map: PadMap) {
            lock(&self.queue).set_map(map);
        }

        pub fn set_capture(&self, on: bool) {
            lock(&self.queue).set_capture(on);
        }

        pub fn take(&self) -> Vec<Todo> {
            lock(&self.queue).take()
        }

        pub fn connected(&self) -> Vec<(String, String)> {
            if self.active.get() {
                return lock(&self.queue).pads();
            }
            Gamepads::connected()
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect()
        }

        /// 按假的手把；第一次用時換掉真的。
        pub fn press_fake(&self, name: &str, down: bool) -> bool {
            let f = self
                .fake
                .borrow_mut()
                .get_or_insert_with(|| {
                    let f = karastella_shell::gamepad::Fake::default();
                    f.set(0, Some(karastella_shell::gamepad::Raw::default()));
                    let g = Gamepads::start_with(Box::new(f.clone()), self.on_signal());
                    if let Some(g) = &g {
                        g.set_window(self.window.get());
                        g.set_active(self.active.get());
                    }
                    *self.pads.borrow_mut() = g;
                    f
                })
                .clone();
            f.press(0, name, down)
        }
    }
}

/// 目前只有 Windows 讀得到手把；Android 的按鍵經 Slint 送來（`quick_tap::pad_of_text`）。
#[cfg(not(windows))]
mod pads {
    use std::rc::Rc;

    use karastella_core::pad::{PadMap, Todo};

    #[derive(Default)]
    pub struct Link;

    #[allow(clippy::unused_self)]
    impl Link {
        pub fn listen(&self, _wake: Rc<dyn Fn()>) {}
        pub fn set_active(&self, _on: bool) {}
        pub fn set_window(&self, _window: isize) {}
        pub fn set_map(&self, _map: PadMap) {}
        pub fn set_capture(&self, _on: bool) {}
        pub fn take(&self) -> Vec<Todo> {
            Vec::new()
        }
        pub fn connected(&self) -> Vec<(String, String)> {
            Vec::new()
        }
        pub fn press_fake(&self, _name: &str, _down: bool) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_offsets_come_from_the_settings_file() {
        let list = |v: &[&str]| Value::List(v.iter().map(|s| Value::Str((*s).into())).collect());
        let table = Value::Table(
            [
                ("undo".to_string(), list(&["X"])),
                ("cycle_target".to_string(), list(&[])),
                ("play_pause".to_string(), Value::Bool(true)),
            ]
            .into_iter()
            .collect(),
        );
        let m = map_of(Some(&table));
        assert_eq!(m.keys(Action::Undo), [Pad::X]);
        assert!(m.keys(Action::CycleTarget).is_empty());
        assert!(m.is_default(Action::PlayPause), "看不懂的照預設");
        assert_eq!(map_of(None), PadMap::default());
        let row = |pad: &str, ms: Value| {
            Value::Table(
                [
                    ("pad".to_string(), Value::Str(pad.into())),
                    ("offset_ms".to_string(), ms),
                ]
                .into_iter()
                .collect(),
            )
        };
        let rows = Value::List(vec![
            row("045e:0b13", Value::Float(-18.5)),
            row("1", Value::Int(4)),
            row("2", Value::Str("x".into())),
            row("3", Value::Float(-1e300)),
        ]);
        let o = offsets_of(Some(&rows));
        assert_eq!(o.len(), 3);
        assert!((o["045e:0b13"] + 18.5).abs() < 1e-9 && (o["1"] - 4.0).abs() < 1e-9);
        assert!((o["3"] + OFFSET_MAX).abs() < 1e-9, "離譜的值當作最大的差");
    }

    #[test]
    fn only_tapping_commands_work_on_this_page() {
        for id in crate::studio_shortcuts::QUICK {
            assert!(allowed(id), "{id}");
        }
        for id in [
            ID,
            "play.back",
            "play.loop.line",
            "play.speed.075",
            "tag.nudge.plus50",
            "tag.target.kana",
            "tag.nextLine",
        ] {
            assert!(allowed(id), "{id}");
        }
        // 開對話框、換工作區、改內容的，以及換到打樁模式（這一頁沒有樁）
        for id in [
            "file.open",
            "file.close",
            "view.fullScreen",
            "tools.options",
            "edit.find",
            "edit.delete",
            "lyric.seg.split",
            "tag.target.stake",
            "tag.stakeMode",
        ] {
            assert!(!allowed(id), "{id}");
        }
    }

    #[test]
    fn hints_follow_the_keys_and_the_gamepad() {
        let (mut assign, taps) = crate::studio_shortcuts::load(None);
        assign.insert("edit.undo".into(), vec!["Ctrl+U".into()]);
        assign.insert("play.loop.line".into(), Vec::new());
        let k = key_hints(&SurfaceKeys::new(&assign, &taps));
        assert_eq!((k.left.as_str(), k.right.as_str()), ("F", "J"));
        assert_eq!((k.undo.as_str(), k.r#loop.as_str()), ("Ctrl+U", ""));
        let p = pad_hints(&PadMap::default());
        assert_eq!((p.left.as_str(), p.right.as_str()), ("LB", "RB"));
        assert_eq!((p.prev.as_str(), p.speed.as_str()), ("↑", "左搖桿"));
        // 只留一顆時兩塊都寫它；清掉的不寫
        let mut m = PadMap::default();
        m.set(Action::Stamp, [Pad::A]);
        m.set(Action::Undo, []);
        m.set(Action::SpeedUp, [Pad::Y]);
        let p = pad_hints(&m);
        assert_eq!((p.left.as_str(), p.right.as_str()), ("A", "A"));
        assert_eq!(p.undo.as_str(), "");
        assert_eq!(p.speed.as_str(), "左搖桿 ← Y");
    }
}
