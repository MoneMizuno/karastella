//! 手把按鍵（選項 ▸ 打點 ▸ 遊戲手把 ▸ 手把按鍵…；docs/design/quick-tap.md §3；Qt 版 `gamepad.py` 的 `GamepadKeysDialog`）。
//!
//! 和鍵盤快捷鍵同一個對話框（`StudioShortcutsDialog`），一列一個動作：按「按下要用的按鍵」後按手把，要用好幾顆就依序按，
//! 停 2 秒算錄完。開著的時候手把由它收，不做打點的動作。設定只存和預設不同的（`tap.gamepad_keys`）。

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use karastella_core::pad::{Action, Pad, PadMap};
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::{Value, store};

use crate::studio_quick::{Quick, Watch, key_name, pad_name};

/// 錄按鍵時，最後一顆按下多久之後算錄完。
const RECORD_IDLE: Duration = Duration::from_secs(2);

fn t(s: &str) -> String {
    crate::tc("Gamepad", "", s)
}

fn ts(s: &str) -> String {
    crate::tc("Shortcuts", "", s)
}

/// 動作的名稱（對話框的第一欄）。
#[must_use]
pub fn action_text(a: Action) -> String {
    t(match a {
        Action::Stamp => "打點（左右交替按，適用於快歌）",
        Action::Undo => "復原",
        Action::PlayPause => "播放／暫停",
        Action::PrevLine => "上一行",
        Action::NextLine => "下一行",
        Action::StepBack => "游標往前一站",
        Action::StepForward => "游標往後一站",
        Action::SeekBack => "倒退",
        Action::SeekForward => "前進",
        Action::LoopLine => "循環這一行",
        Action::CycleTarget => "切換打點對象",
        Action::SpeedDown => "降低速度",
        Action::SpeedUp => "提高速度",
        Action::Exit => "結束（按住 1 秒）",
    })
}

/// 好幾顆按鍵寫在一起。
#[must_use]
pub fn keys_text(keys: &[Pad]) -> String {
    keys.iter()
        .map(|p| key_name(*p))
        .collect::<Vec<_>>()
        .join(&ts("、"))
}

/// 對話框的內容（和畫面無關，單元測試用它）。
pub struct State {
    map: PadMap,
    pub current: Action,
    /// 「還原這一項」回到哪裡
    before: Option<(Action, Vec<Pad>)>,
    /// 錄製中：錄到的
    recording: Option<Vec<Pad>>,
}

impl State {
    #[must_use]
    pub fn new(map: PadMap) -> State {
        State {
            map,
            current: Action::Stamp,
            before: None,
            recording: None,
        }
    }

    #[must_use]
    pub fn map(&self) -> &PadMap {
        &self.map
    }

    #[must_use]
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    #[must_use]
    pub fn ok_enabled(&self) -> bool {
        self.map.conflicts().is_empty()
    }

    /// 一列：（動作, 按鍵, 衝突）。
    #[must_use]
    pub fn row(&self, a: Action) -> (String, String, String) {
        let clash: Vec<String> = self
            .map
            .conflicts()
            .iter()
            .filter(|(_, who)| who.contains(&a))
            .flat_map(|(p, who)| {
                who.iter().filter(|o| **o != a).map(|o| {
                    crate::tf(
                        "Gamepad",
                        "{0} 與「{1}」相同",
                        &[&key_name(*p), &action_text(*o)],
                    )
                })
            })
            .collect();
        (
            action_text(a),
            keys_text(self.map.keys(a)),
            clash.join(&ts("；")),
        )
    }

    /// 清單下面的一句；`pad`：接著的手把的名稱。
    #[must_use]
    pub fn status(&self, pad: Option<&str>) -> String {
        if let Some(got) = &self.recording {
            return if got.is_empty() {
                t("請按手把上要使用的按鍵。使用多個按鍵時，請依序各按一次；停止 2 秒後結束錄製。")
            } else {
                crate::tf(
                    "Gamepad",
                    "已錄製 {0}。若要再加入按鍵，請繼續按。",
                    &[&keys_text(got)],
                )
            };
        }
        let bad = self.map.conflicts();
        if !bad.is_empty() {
            let names: Vec<String> = Action::ALL
                .iter()
                .filter(|a| bad.iter().any(|(_, who)| who.contains(a)))
                .map(|a| action_text(*a))
                .collect();
            return crate::tf(
                "Shortcuts",
                "按鍵有衝突，請先修正，才能按「確定」：{0}",
                &[&names.join(&ts("、"))],
            );
        }
        match pad {
            None => t("未連接手把。連接後才能錄製按鍵。"),
            Some(n) => crate::tf(
                "Gamepad",
                "已連線：{0}。請選取一個項目，按「錄製」，再按手把上的按鍵。",
                &[&pad_name(n)],
            ),
        }
    }

    /// 還原這一項、清除、重設為預設能不能按。
    #[must_use]
    pub fn buttons(&self) -> (bool, bool, bool) {
        let a = self.current;
        (
            self.before.as_ref().is_some_and(|b| b.0 == a),
            !self.map.keys(a).is_empty(),
            !self.map.is_default(a),
        )
    }

    pub fn select(&mut self, a: Action) {
        self.recording = None;
        self.current = a;
    }

    fn keep(&mut self) {
        let a = self.current;
        self.before = Some((a, self.map.keys(a).to_vec()));
    }

    /// 開始錄；已經在錄時＝不等了。回 true＝開始了。
    pub fn record(&mut self) -> bool {
        if self.recording.take().is_some() {
            return false;
        }
        self.keep();
        self.recording = Some(Vec::new());
        true
    }

    /// 手把按了一顆；沒有在錄時不管，回 false。
    pub fn button(&mut self, p: Pad) -> bool {
        let Some(got) = self.recording.as_mut() else {
            return false;
        };
        if !got.contains(&p) {
            got.push(p);
        }
        let got = got.clone();
        self.map.set(self.current, got);
        true
    }

    pub fn finish(&mut self) {
        self.recording = None;
    }

    pub fn undo(&mut self) {
        self.recording = None;
        if let Some((a, keys)) = self.before.take() {
            self.map.set(a, keys);
        }
    }

    pub fn clear(&mut self) {
        self.recording = None;
        self.keep();
        self.map.set(self.current, []);
    }

    pub fn reset(&mut self) {
        self.recording = None;
        self.keep();
        self.map.reset(self.current);
    }

    pub fn reset_all(&mut self) {
        self.recording = None;
        self.before = None;
        self.map = PadMap::default();
    }
}

/// 寫進設定檔：只存和預設不同的；都是預設時拿掉那個鍵。
///
/// # Errors
/// 寫不進去（核心的代碼）。
pub fn save(dir: &ConfigDir, map: &PadMap) -> Result<(), String> {
    const PATH: [&str; 2] = ["tap", "gamepad_keys"];
    let changes = map.changes();
    let change = if changes.is_empty() {
        Change::reset(&PATH)
    } else {
        Change::set(
            &PATH,
            Value::Table(
                changes
                    .into_iter()
                    .map(|(a, keys)| {
                        let keys = keys.iter().map(|p| Value::Str(p.id().into())).collect();
                        (a.id().to_string(), Value::List(keys))
                    })
                    .collect(),
            ),
        )
    };
    store::save(dir, &[change]).map_err(|e| e.diagnostic().code)
}

/// 開對話框要主視窗給的東西。
pub struct Host {
    pub quick: Rc<Quick>,
    /// 程式設定資料夾（沒有＝改了只在這次有效）
    pub config: Option<Rc<ConfigDir>>,
    /// 按了確定、已經生效：存檔的結果（沒有設定資料夾時 None）
    #[allow(clippy::type_complexity)]
    pub applied: Rc<dyn Fn(Option<Result<(), String>>)>,
}

/// 開著的手把按鍵對話框（主視窗留著它，測試指令照它做）。
pub struct Dialog {
    pub dlg: crate::StudioShortcutsDialog,
    pub state: RefCell<State>,
    host: Option<Host>,
    /// 錄到最後一顆之後等多久
    idle: slint::Timer,
    watch: RefCell<Option<Watch>>,
}

fn texts() -> crate::ShortcutsText {
    crate::ShortcutsText {
        title: t("手把按鍵").into(),
        action: ts("動作").into(),
        keys: t("手把的按鍵").into(),
        conflict: ts("衝突").into(),
        record: t("錄製(&E)").into(),
        undo: ts("還原這一項(&U)").into(),
        clear: ts("清除(&L)").into(),
        reset: ts("重設為預設(&R)").into(),
        reset_all: ts("全部重設(&A)").into(),
        cancel: ts("取消").into(),
        ok: ts("確定").into(),
    }
}

impl Dialog {
    /// 照目前的內容重畫；`pad`：接著的手把的名稱。
    fn paint(&self, pad: Option<&str>) {
        let st = self.state.borrow();
        let mut rows = vec![crate::ShortcutRow {
            group: true,
            name: t("打點模式與快速打點").into(),
            ..crate::ShortcutRow::default()
        }];
        rows.extend(Action::ALL.into_iter().map(|a| {
            let (name, keys, problem) = st.row(a);
            crate::ShortcutRow {
                group: false,
                name: name.into(),
                keys: keys.into(),
                problem: problem.into(),
                selected: a == st.current,
            }
        }));
        let at = rows.iter().position(|r| r.selected);
        self.dlg
            .set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        let (undo, clear, reset) = st.buttons();
        self.dlg.set_can_record(pad.is_some());
        self.dlg.set_can_undo(undo);
        self.dlg.set_can_clear(clear);
        self.dlg.set_can_reset(reset);
        self.dlg.set_ok_enabled(st.ok_enabled());
        self.dlg.set_status(st.status(pad).into());
        self.dlg
            .invoke_show_row(at.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
    }

    pub fn refresh(&self) {
        let pad = self.host.as_ref().and_then(|h| h.quick.connected());
        self.paint(pad.as_ref().map(|p| p.1.as_str()));
    }

    /// 手把按了一顆：錄下來，重新等 2 秒。
    fn button(self: &Rc<Self>, p: Pad) {
        if !self.state.borrow_mut().button(p) {
            return;
        }
        self.refresh();
        let me = Rc::downgrade(self);
        self.idle
            .start(slint::TimerMode::SingleShot, RECORD_IDLE, move || {
                if let Some(d) = me.upgrade() {
                    d.state.borrow_mut().finish();
                    d.refresh();
                }
            });
    }

    /// 改內容的一個動作（停掉等待、重畫）。
    fn edit(&self, f: impl FnOnce(&mut State)) {
        self.idle.stop();
        f(&mut self.state.borrow_mut());
        self.refresh();
    }

    /// 確定：沒有衝突才存、馬上生效。回 true＝關掉。
    fn ok(&self) -> bool {
        let Some(h) = &self.host else { return true };
        let map = {
            let mut st = self.state.borrow_mut();
            st.finish();
            if !st.ok_enabled() {
                return false;
            }
            st.map().clone()
        };
        let saved = h.config.as_deref().map(|d| save(d, &map));
        match &saved {
            Some(Ok(())) => h.quick.reload(),
            // 沒有設定資料夾：這次執行期間有效
            None => h.quick.use_map(map),
            Some(Err(_)) => {}
        }
        (h.applied)(saved);
        true
    }

    /// 收起來：手把交還給打點。
    fn close(&self) {
        self.idle.stop();
        *self.watch.borrow_mut() = None;
        if let Some(h) = &self.host {
            h.quick.set_grab(None);
        }
        let _ = crate::window_stack::hide(&self.dlg);
    }

    /// 測試指令（`studio --command`）：`gamepad.keys.select:<動作>`、`.record`、`.undo`、`.clear`、`.reset`、`.resetAll`、`.ok`、
    /// `.cancel`、`.dump`（印出和預設不同的、有衝突的與狀態）。
    pub fn test_command(&self, cmd: &str) -> bool {
        let rest = cmd.strip_prefix("gamepad.keys.").unwrap_or(cmd);
        if let Some(a) = rest.strip_prefix("select:") {
            let Some(i) = Action::ALL.iter().position(|x| x.id() == a) else {
                return false;
            };
            self.dlg
                .invoke_row_clicked(i32::try_from(i + 1).unwrap_or(-1));
            return true;
        }
        match rest {
            "record" => self.dlg.invoke_record(),
            "undo" => self.dlg.invoke_undo(),
            "clear" => self.dlg.invoke_clear(),
            "reset" => self.dlg.invoke_reset(),
            "resetAll" => self.dlg.invoke_reset_all(),
            "ok" => self.dlg.invoke_ok(),
            "cancel" => self.dlg.invoke_cancel(),
            "dump" => {
                let st = self.state.borrow();
                for a in Action::ALL {
                    let (name, keys, problem) = st.row(a);
                    if !st.map().is_default(a) || !problem.is_empty() {
                        println!("測試：手把按鍵 {}｜{name}｜{keys}｜{problem}", a.id());
                    }
                }
                println!(
                    "測試：手把按鍵狀態「{}」（確定：{}）",
                    self.dlg.get_status(),
                    st.ok_enabled()
                );
            }
            _ => return false,
        }
        true
    }
}

/// 建對話框、接好回呼（不顯示）。`host` 沒有給時是畫圖用的樣本。
fn build(map: PadMap, host: Option<Host>) -> Option<Rc<Dialog>> {
    let dlg = crate::StudioShortcutsDialog::new().ok()?;
    dlg.set_text(texts());
    let d = Rc::new(Dialog {
        dlg,
        state: RefCell::new(State::new(map)),
        host,
        idle: slint::Timer::default(),
        watch: RefCell::new(None),
    });
    let me = Rc::downgrade(&d);
    let with = move |me: &Weak<Dialog>, f: &dyn Fn(&Rc<Dialog>)| {
        if let Some(d) = me.upgrade() {
            f(&d);
        }
    };
    {
        let me = me.clone();
        d.dlg.on_row_clicked(move |i| {
            // 第 0 列是組的標題
            let a = usize::try_from(i - 1)
                .ok()
                .and_then(|i| Action::ALL.get(i).copied());
            if let Some(a) = a {
                with(&me, &|d| d.edit(|s| s.select(a)));
            }
        });
    }
    {
        let me = me.clone();
        d.dlg.on_record(move || {
            with(&me, &|d| {
                d.edit(|s| {
                    s.record();
                });
            });
        });
    }
    {
        let me = me.clone();
        d.dlg.on_undo(move || with(&me, &|d| d.edit(State::undo)));
    }
    {
        let me = me.clone();
        d.dlg.on_clear(move || with(&me, &|d| d.edit(State::clear)));
    }
    {
        let me = me.clone();
        d.dlg.on_reset(move || with(&me, &|d| d.edit(State::reset)));
    }
    {
        let me = me.clone();
        d.dlg
            .on_reset_all(move || with(&me, &|d| d.edit(State::reset_all)));
    }
    {
        let me = me.clone();
        d.dlg.on_ok(move || {
            with(&me, &|d| {
                if d.ok() {
                    d.close();
                } else {
                    d.refresh();
                }
            });
        });
    }
    {
        let me = me.clone();
        d.dlg.on_cancel(move || with(&me, &|d| d.close()));
    }
    d.refresh();
    Some(d)
}

/// 開手把按鍵：建好、顯示、拉到最前。
#[must_use]
pub fn open(host: Host) -> Option<Rc<Dialog>> {
    use slint::ComponentHandle;
    let quick = host.quick.clone();
    let d = build(quick.map(), Some(host))?;
    let me = Rc::downgrade(&d);
    quick.set_grab(Some(Rc::new(move |p, _at, _pad| {
        if let Some(d) = me.upgrade() {
            d.button(p);
        }
    })));
    let me = Rc::downgrade(&d);
    *d.watch.borrow_mut() = Some(quick.watch(Rc::new(move || {
        if let Some(d) = me.upgrade() {
            d.refresh();
        }
    })));
    let me = Rc::downgrade(&d);
    crate::window_stack::on_close(&d.dlg, move || {
        if let Some(d) = me.upgrade() {
            d.close();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let _ = crate::window_stack::show(&d.dlg);
    crate::raise(d.dlg.window());
    println!("手把按鍵：開");
    Some(d)
}

/// 畫圖用的樣本（`cargo xtask ui-shots`）：預設的按鍵，接著一支手把；不顯示。
#[must_use]
pub fn sample() -> Option<Rc<Dialog>> {
    let d = build(PadMap::default(), None)?;
    d.paint(Some("Xbox Wireless Controller"));
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_takes_several_buttons_and_can_be_undone() {
        let mut s = State::new(PadMap::default());
        assert_eq!(s.row(Action::Stamp).1, "LB、RB、A");
        assert!(!s.button(Pad::X), "沒有在錄");
        s.select(Action::Undo);
        assert!(s.record());
        assert!(s.status(None).starts_with("請按手把上"));
        s.button(Pad::X);
        s.button(Pad::Y);
        s.button(Pad::X);
        assert!(s.status(None).starts_with("已錄製 X、Y"));
        s.finish();
        // 和別的動作相同：說是哪一個、不能按確定
        let (_, keys, clash) = s.row(Action::Undo);
        assert_eq!(keys, "X、Y");
        assert!(
            clash.contains("X 與「切換打點對象」相同") && clash.contains("Y 與「循環這一行」相同")
        );
        assert!(!s.ok_enabled() && s.status(None).starts_with("按鍵有衝突"));
        assert_eq!(s.buttons(), (true, true, true));
        s.undo();
        assert_eq!(s.row(Action::Undo).1, "B");
        assert!(s.ok_enabled() && !s.buttons().0);
        // 換到別的動作時還原的是那一項自己的
        s.clear();
        s.select(Action::Exit);
        assert!(!s.buttons().0);
        s.reset_all();
        assert_eq!(s.map(), &PadMap::default());
    }

    #[test]
    fn the_status_line_names_the_gamepad() {
        let s = State::new(PadMap::default());
        assert!(s.status(None).starts_with("未連接"));
        assert!(
            s.status(Some("Test Gamepad"))
                .starts_with("已連線：Test Gamepad")
        );
        assert!(
            s.status(Some("")).starts_with("已連線：Xbox 相容手把"),
            "問不到名稱"
        );
    }
}
