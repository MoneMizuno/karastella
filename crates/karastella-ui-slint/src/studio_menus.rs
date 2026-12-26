//! Studio Rust 版的指令表：選單列、右鍵專用、只有快捷鍵的指令。
//! 資料在 `studio_menus_data.rs`，由 `tools/gen_studio_menus.py` 從 Qt 版的 `apps/karastella_studio/menus.py` 產生
//! （同一份來源；check 的 i18n 一項比對有沒有過期）。文字是繁中原文含助記符（例「檔案(&F)」），
//! 譯文照 S-2 用 `apps/i18n/ui_*.ts`（情境 `Menu`、區分註記＝指令 ID）。

/// 選單裡的一格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Node {
    /// 一個指令：（指令 ID, 文字）。
    Item(&'static str, &'static str),
    /// 子選單。
    Menu(Menu),
    /// 分隔線。
    Separator,
}

/// 子選單（或選單列上的一個選單）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Menu {
    pub id: &'static str,
    pub text: &'static str,
    /// 內容（全部或固定項目以外的）由程式填（最近開啟、軌、演唱者、裝置…）；程式填的項目不設助記符，
    /// 外部文字的 `&` 寫成 `&&`（studio-ui §3.3）。
    pub dynamic: bool,
    pub children: &'static [Node],
}

impl Node {
    /// 這一格的 ID 與文字（分隔線沒有）。
    #[must_use]
    pub fn id_text(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Node::Item(id, text) => Some((id, text)),
            Node::Menu(m) => Some((m.id, m.text)),
            Node::Separator => None,
        }
    }
}

include!("studio_menus_data.rs");

/// 快捷鍵在哪裡有效（studio-ui §4.1；照 Qt 版的 `registry.surface`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// 整個主視窗（放在選單列上）。
    Global,
    /// 指令面（歌詞表、時間軸）有焦點時。
    Surface,
    /// 文字面板。
    Text,
}

// 快捷鍵表（由 apps/tests/test_rust_shortcuts.py 從 Qt 版的主視窗產生）
include!("studio_shortcuts_data.rs");

/// Qt 的可攜寫法的一組按鍵（例「Ctrl+Shift+E」「Ctrl++」「,」「F3」）換成 Slint 的 `Keys::from_parts` 的各段。
/// 標點用 Slint 的名稱（Comma、Plus…），在不同鍵盤配置上照樣能按（Slint 會忽略 Shift）；
/// 換不過去的（多媒體鍵與複製、復原這類專用鍵，Shift＋標點這種看配置的組合）回 `None`。
#[must_use]
pub fn qt_key_parts(qt: &str) -> Option<Vec<&'static str>> {
    let (mods, key) = if qt == "+" {
        ("", "+")
    } else if let Some(m) = qt.strip_suffix("++") {
        (m, "+")
    } else {
        qt.rsplit_once('+').unwrap_or(("", qt))
    };
    let mut parts = Vec::new();
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        parts.push(match m {
            "Ctrl" => "Control",
            "Shift" => "Shift",
            "Alt" => "Alt",
            "Meta" => "Meta",
            _ => return None,
        });
    }
    parts.push(slint_key_name(key)?);
    Some(parts)
}

fn slint_key_name(key: &str) -> Option<&'static str> {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    const DIGITS: [&str; 10] = [
        "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
        "Digit9",
    ];
    const F: [&str; 24] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14",
        "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_uppercase() {
            return Some(LETTERS[(c as u8 - b'A') as usize]);
        }
        if c.is_ascii_digit() {
            return Some(DIGITS[(c as u8 - b'0') as usize]);
        }
        return Some(match c {
            ',' => "Comma",
            '.' => "Period",
            '/' => "Slash",
            '\\' => "BackSlash",
            '-' => "HyphenMinus",
            '=' => "Equals",
            '+' => "Plus",
            '[' => "OpenBracket",
            ']' => "CloseBracket",
            ';' => "Semicolon",
            '\'' => "Quote",
            '`' => "BackQuote",
            _ => return None,
        });
    }
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<usize>().ok()) {
        return F.get(n.checked_sub(1)?).copied();
    }
    Some(match key {
        "Backspace" => "Backspace",
        "Tab" => "Tab",
        "Return" | "Enter" => "Return",
        "Esc" => "Escape",
        "Del" => "Delete",
        "Ins" => "Insert",
        "Space" => "Space",
        "Left" => "LeftArrow",
        "Right" => "RightArrow",
        "Up" => "UpArrow",
        "Down" => "DownArrow",
        "Home" => "Home",
        "End" => "End",
        "PgUp" => "PageUp",
        "PgDown" => "PageDown",
        _ => return None,
    })
}

/// Qt 的寫法換成 Slint 的 `Keys`（換不過去的回 `None`）。
#[must_use]
pub fn qt_keys(qt: &str) -> Option<slint::Keys> {
    slint::Keys::from_parts(qt_key_parts(qt)?).ok()
}

/// 這個指令的快捷鍵（Qt 的寫法）與範圍；沒有快捷鍵的回 `None`。
#[must_use]
pub fn shortcuts_of(id: &str) -> Option<(Scope, &'static [&'static str])> {
    SHORTCUTS
        .iter()
        .find(|(i, _, _)| *i == id)
        .map(|(_, s, k)| (*s, *k))
}

/// 選單列上顯示（也由選單列攔下）的預設快捷鍵：全域範圍的指令、第一組換得過去的。
#[must_use]
pub fn menubar_shortcut(id: &str) -> Option<slint::Keys> {
    match shortcuts_of(id)? {
        (Scope::Global, keys) => keys.iter().find_map(|k| qt_keys(k)),
        _ => None,
    }
}
// 選單列的走訪順序（build.rs 產生；`StudioCommands` 的索引）
include!(concat!(env!("OUT_DIR"), "/studio_ids.rs"));

/// 主視窗的指令狀態（`StudioCommands`）：照指令 ID 設「做好了」「能不能按」，按下時照 ID 回報。
/// 還沒登記的指令不出現；子選單與分隔線跟著自動出現或消失（ui/studio.slint）。
pub struct Commands {
    shown: std::rc::Rc<Rows<bool>>,
    enabled: std::rc::Rc<Rows<bool>>,
    shortcuts: std::rc::Rc<Rows<slint::Keys>>,
    checked: std::rc::Rc<Rows<bool>>,
    /// 動態子選單的內容（照 [`dynamic_menus`] 的順序）
    dynamic: std::rc::Rc<Rows<slint::ModelRc<crate::DynItem>>>,
    gate: std::rc::Rc<Gate>,
    /// 打字的框有焦點時先讓出來的快捷鍵：（第幾個指令, 原本的）
    lent: std::cell::RefCell<Vec<(usize, slint::Keys)>>,
    /// 各指令自己的條件（[`Commands::enable`]）；畫面上能按＝它成立、而且沒有被整批停用
    wanted: std::cell::RefCell<Vec<bool>>,
    /// 各指令被哪些原因整批停用（[`Block`] 的位元）
    blocked: std::cell::RefCell<Vec<u8>>,
    /// 現在成立的原因（[`Block`] 的位元）
    blocks: std::cell::Cell<u8>,
}

/// 選單開著的時候，選單的內容先不動，收起來再一次換上（單一視窗，Android：選單由 Slint 自己畫）。
///
/// Slint 只要選單裡有一項變了（能不能按、快捷鍵、名稱），就把每一項重新編號；已經打開的選單拿的是舊的編號，按下去找不到
/// 那一項，什麼都不做、也不說。打字的框開著時點選單一定會變：焦點離開，改的字套用、「復原」的快捷鍵放回去——
/// 改完字點「儲存專案」就沒有存到。
struct Gate {
    ui: slint::Weak<crate::StudioWindow>,
    /// 等選單收起來
    late: slint::Timer,
    /// 把留著的換上
    apply: std::cell::RefCell<Vec<Box<dyn Fn()>>>,
    /// 「復原」「重做」後面的步驟名稱
    names: std::cell::RefCell<[slint::SharedString; 2]>,
}

impl Gate {
    fn shut(&self) -> bool {
        use slint::ComponentHandle;
        crate::window_stack::single()
            && self
                .ui
                .upgrade()
                .is_some_and(|ui| crate::window_stack::popup_open(ui.window()))
    }

    fn put_names(&self) {
        use slint::ComponentHandle;
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<crate::StudioCommands>();
            let [undo, redo] = self.names.borrow().clone();
            g.set_undo_name(undo);
            g.set_redo_name(redo);
        }
    }

    fn wait(self: &std::rc::Rc<Self>) {
        if self.late.running() {
            return;
        }
        let gate = std::rc::Rc::downgrade(self);
        self.late.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(30),
            move || {
                let Some(gate) = gate.upgrade().filter(|g| !g.shut()) else {
                    return;
                };
                gate.late.stop();
                for f in gate.apply.borrow().iter() {
                    f();
                }
                gate.put_names();
            },
        );
    }
}

/// 選單的一種內容，一個指令一列：現在的（`now`，程式都看它），與畫面上的（`seen`；選單開著時先不跟）。
struct Rows<T: 'static> {
    now: slint::VecModel<T>,
    seen: std::rc::Rc<slint::VecModel<T>>,
    gate: std::rc::Rc<Gate>,
}

impl<T: Clone + PartialEq + 'static> Rows<T> {
    fn new(gate: &std::rc::Rc<Gate>, rows: Vec<T>) -> std::rc::Rc<Self> {
        let me = std::rc::Rc::new(Self {
            now: slint::VecModel::from(rows.clone()),
            seen: std::rc::Rc::new(slint::VecModel::from(rows)),
            gate: gate.clone(),
        });
        let weak = std::rc::Rc::downgrade(&me);
        gate.apply.borrow_mut().push(Box::new(move || {
            use slint::Model;
            let Some(me) = weak.upgrade() else { return };
            for (i, v) in me.now.iter().enumerate() {
                if me.seen.row_data(i).as_ref() != Some(&v) {
                    me.seen.set_row_data(i, v);
                }
            }
        }));
        me
    }

    fn row_data(&self, i: usize) -> Option<T> {
        slint::Model::row_data(&self.now, i)
    }

    fn set_row_data(&self, i: usize, v: T) {
        use slint::Model;
        self.now.set_row_data(i, v.clone());
        if self.gate.shut() {
            self.gate.wait();
        } else {
            self.seen.set_row_data(i, v);
        }
    }
}

/// 整批停用的原因。和各指令自己的條件分開記：原因消失時，各指令回到自己當時的條件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// 多段選取：只作用在一段的指令
    Segments = 1,
    /// 原始碼模式：會改文件的指令
    Source = 2,
    /// 打點中：會改字、改切分、改選取範圍的指令
    Tapping = 4,
}

/// 動態子選單的 ID（走訪順序＝`StudioCommands.dynamic` 的索引；build.rs 用同一個順序產生選單列）。
#[must_use]
pub fn dynamic_menus() -> Vec<&'static str> {
    menus()
        .into_iter()
        .filter(|m| m.dynamic)
        .map(|m| m.id)
        .collect()
}

/// 這個指令所在的互斥群組：（可以都不勾, 同一組的指令 ID）。
#[must_use]
pub fn exclusive_group(id: &str) -> Option<(bool, &'static [&'static str])> {
    EXCLUSIVE
        .iter()
        .find(|(_, ids)| ids.contains(&id))
        .map(|(o, ids)| (*o, *ids))
}

/// 按下一個可勾選的指令後的勾選狀態（Qt 的 `QAction`／`QActionGroup` 的規則）：一般的切換；互斥的一組按下的那一個勾上、
/// 其他取消（可以都不勾的一組，再按一次勾著的就取消）。回傳要改的（指令 ID, 勾不勾）。
#[must_use]
pub fn toggled(id: &'static str, now: impl Fn(&str) -> bool) -> Vec<(&'static str, bool)> {
    match exclusive_group(id) {
        Some((optional, ids)) => {
            let on = !(optional && now(id));
            let mut out = vec![(id, on)];
            if on {
                out.extend(ids.iter().filter(|o| **o != id).map(|o| (*o, false)));
            }
            out
        }
        None => vec![(id, !now(id))],
    }
}

impl Commands {
    /// 全部先不出現、能按、快捷鍵照預設（`menubar_shortcut`）；按下時呼叫 `on`（指令 ID）。
    pub fn attach(ui: &crate::StudioWindow, on: impl Fn(&'static str) + 'static) -> Self {
        use slint::ComponentHandle;
        let gate = std::rc::Rc::new(Gate {
            ui: ui.as_weak(),
            late: slint::Timer::default(),
            apply: std::cell::RefCell::default(),
            names: std::cell::RefCell::default(),
        });
        let shown = Rows::new(&gate, vec![false; STUDIO_IDS.len()]);
        let enabled = Rows::new(&gate, vec![true; STUDIO_IDS.len()]);
        let shortcuts = Rows::new(
            &gate,
            STUDIO_IDS
                .iter()
                .map(|id| menubar_shortcut(id).unwrap_or_default())
                .collect(),
        );
        let checked = Rows::new(&gate, vec![false; STUDIO_IDS.len()]);
        let dynamic = Rows::new(
            &gate,
            dynamic_menus()
                .iter()
                .map(|_| slint::ModelRc::new(slint::VecModel::<crate::DynItem>::default()))
                .collect(),
        );
        let g = ui.global::<crate::StudioCommands>();
        g.set_dynamic(slint::ModelRc::from(dynamic.seen.clone()));
        g.set_checked(slint::ModelRc::from(checked.seen.clone()));
        g.set_shown(slint::ModelRc::from(shown.seen.clone()));
        g.set_enabled(slint::ModelRc::from(enabled.seen.clone()));
        g.set_shortcuts(slint::ModelRc::from(shortcuts.seen.clone()));
        g.set_studio_name(
            karastella_core::brand::english(karastella_core::brand::App::Studio).into(),
        );
        let chk = checked.clone();
        let w = ui.as_weak();
        let run = std::rc::Rc::new(move |i: i32| {
            // 從選單列、快捷鍵來的：開著對話框時不做，把它帶到前面（選單列在 Windows 上是系統畫的，畫面那一層擋不到）
            if !FROM_CODE.with(std::cell::Cell::get)
                && w.upgrade()
                    .is_some_and(|ui| crate::window_stack::refused(&ui))
            {
                return;
            }
            if let Some(id) = usize::try_from(i).ok().and_then(|i| STUDIO_IDS.get(i)) {
                // 走查「點了就有做」時看的（電腦版各指令自己寫）
                #[cfg(target_os = "android")]
                crate::say!("指令：{id}");
                // 可勾選的：先照規則改狀態（選單項目在這個回呼結束後照 checked 重設），再回報
                let mut was = Vec::new();
                if CHECKABLE.contains(id) {
                    let now = |x: &str| {
                        Self::index(x)
                            .and_then(|k| chk.row_data(k))
                            .unwrap_or(false)
                    };
                    for (x, v) in toggled(id, now) {
                        if let Some(k) = Self::index(x) {
                            was.push((k, chk.row_data(k).unwrap_or(false)));
                            chk.set_row_data(k, v);
                        }
                    }
                }
                NOT_DONE.with(|c| c.set(false));
                on(id);
                if NOT_DONE.with(|c| c.replace(false)) {
                    for (k, v) in was {
                        chk.set_row_data(k, v);
                    }
                }
            }
        });
        g.on_activated(move |i| {
            let run = run.clone();
            let before = IN_ACTIVATED.with(|c| c.replace(true));
            after_menu(move || run(i));
            IN_ACTIVATED.with(|c| c.set(before));
        });
        Self {
            shown,
            enabled,
            shortcuts,
            checked,
            dynamic,
            gate,
            lent: std::cell::RefCell::default(),
            wanted: std::cell::RefCell::new(vec![true; STUDIO_IDS.len()]),
            blocked: std::cell::RefCell::new(vec![0; STUDIO_IDS.len()]),
            blocks: std::cell::Cell::default(),
        }
    }

    /// 換掉一個動態子選單的內容（和現在一樣時不動，選單不會閃）。不是動態子選單的 ID 回 false。
    pub fn set_dynamic(&self, menu_id: &str, mut items: Vec<crate::DynItem>) -> bool {
        use slint::Model;
        // Android 的選單列不認助記符（「&1 檔名」）
        if cfg!(target_os = "android") {
            for x in &mut items {
                x.title = crate::menu_label(&x.title).into();
            }
        }
        let Some(d) = dynamic_menus().iter().position(|m| *m == menu_id) else {
            return false;
        };
        let same = self.dynamic.row_data(d).is_some_and(|now| {
            now.row_count() == items.len()
                && items
                    .iter()
                    .enumerate()
                    .all(|(j, x)| now.row_data(j).as_ref() == Some(x))
        });
        if !same {
            self.dynamic
                .set_row_data(d, slint::ModelRc::new(slint::VecModel::from(items)));
        }
        true
    }

    /// 動態子選單現在每一項的字。
    #[must_use]
    pub fn dynamic_titles(&self, menu_id: &str) -> Vec<slint::SharedString> {
        dynamic_menus()
            .iter()
            .position(|m| *m == menu_id)
            .map(|d| titles(self.dynamic.row_data(d)))
            .unwrap_or_default()
    }

    /// 動態子選單的項目被按下時呼叫 `on`（子選單 ID, 第幾項, 按下時畫面上每一項的字）。單一視窗時選單開著內容先不換，
    /// 第幾項要和現在的比過才能用；PC 的選單由系統畫，不比（`None`）。
    pub fn on_dynamic(
        ui: &crate::StudioWindow,
        on: impl Fn(&'static str, usize, Option<Vec<slint::SharedString>>) + 'static,
    ) {
        use slint::{ComponentHandle, Model};
        let menus = dynamic_menus();
        let w = ui.as_weak();
        let run = std::rc::Rc::new(move |d: i32, j: i32, picked| {
            if !FROM_CODE.with(std::cell::Cell::get)
                && w.upgrade()
                    .is_some_and(|ui| crate::window_stack::refused(&ui))
            {
                return;
            }
            if let (Some(m), Ok(j)) = (
                usize::try_from(d).ok().and_then(|d| menus.get(d)),
                usize::try_from(j),
            ) {
                #[cfg(target_os = "android")]
                crate::say!("指令：{m} 第 {j} 項");
                on(m, j, picked);
            }
        });
        let at = ui.as_weak();
        ui.global::<crate::StudioCommands>()
            .on_dynamic_activated(move |d, j| {
                let run = run.clone();
                let from_menu =
                    crate::window_stack::single() && !FROM_CODE.with(std::cell::Cell::get);
                let picked = at
                    .upgrade()
                    .filter(|_| from_menu)
                    .and_then(|ui| {
                        let all = ui.global::<crate::StudioCommands>().get_dynamic();
                        all.row_data(usize::try_from(d).ok()?)
                    })
                    .map(|m| titles(Some(m)));
                after_menu(move || run(d, j, picked));
            });
    }

    /// 測試用：照選單被按下的同一條路按動態子選單的第幾項。
    pub fn trigger_dynamic(ui: &crate::StudioWindow, menu_id: &str, j: usize) -> bool {
        use slint::ComponentHandle;
        dynamic_menus()
            .iter()
            .position(|m| *m == menu_id)
            .is_some_and(|d| {
                from_code(|| {
                    ui.global::<crate::StudioCommands>()
                        .invoke_dynamic_activated(
                            i32::try_from(d).unwrap_or(-1),
                            i32::try_from(j).unwrap_or(-1),
                        );
                });
                true
            })
    }

    /// 在指令的處理裡叫：這次沒有做（例：打到一半的字要先決定）。剛才照規則切換的勾選放回去。
    pub fn not_done() {
        NOT_DONE.with(|c| c.set(true));
    }

    /// 勾不勾（程式從別處改，例：用快捷鍵換了播放速度）。互斥的一組照規則把其他的取消。不在選單列的 ID 回 false。
    pub fn check(&self, id: &str, on: bool) -> bool {
        let Some(i) = Self::index(id) else {
            return false;
        };
        if on && let Some((_, ids)) = exclusive_group(id) {
            for o in ids.iter().filter(|o| **o != id) {
                if let Some(k) = Self::index(o)
                    && self.checked.row_data(k) == Some(true)
                {
                    self.checked.set_row_data(k, false);
                }
            }
        }
        if self.checked.row_data(i) != Some(on) {
            self.checked.set_row_data(i, on);
        }
        true
    }

    /// 現在勾著嗎。
    #[must_use]
    pub fn is_checked(&self, id: &str) -> bool {
        Self::index(id).and_then(|i| self.checked.row_data(i)) == Some(true)
    }

    /// 現在能不能按；不在選單裡的（只有鍵盤用的，例：延伸選取）沒有停用這回事。
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        Self::index(id).is_none_or(|i| self.enabled.row_data(i) == Some(true))
    }

    /// 全部指令現在的狀態（指令 ID → 出現、能按、勾著）與動態子選單的內容；和 Qt 版逐項比對用。
    #[must_use]
    pub fn states(&self) -> serde_json::Value {
        use slint::Model;
        let on = |m: &Rows<bool>, i: usize| m.row_data(i) == Some(true);
        let ids: serde_json::Map<String, serde_json::Value> = STUDIO_IDS
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let v = [
                    on(&self.shown, i),
                    on(&self.enabled, i),
                    on(&self.checked, i),
                ];
                ((*id).to_string(), v.to_vec().into())
            })
            .collect();
        let menus: serde_json::Map<String, serde_json::Value> = dynamic_menus()
            .into_iter()
            .enumerate()
            .map(|(k, id)| {
                let items: Vec<serde_json::Value> = self
                    .dynamic
                    .row_data(k)
                    .map(|m| m.iter().collect::<Vec<_>>())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|x| serde_json::json!([x.title.as_str(), x.enabled, x.checked]))
                    .collect();
                (id.to_string(), items.into())
            })
            .collect();
        serde_json::json!({ "commands": ids, "menus": menus })
    }

    /// 打字的框有沒有焦點：有的時候，復原、重做的快捷鍵從選單列拿掉，讓框自己處理——介面庫先比選單列的快捷鍵，
    /// 不讓的話在文字面板按 Ctrl+Z 復原的是整份文件，不是剛打的字。焦點離開就放回去。
    pub fn lend_undo(&self, typing: bool) {
        let mut lent = self.lent.borrow_mut();
        if !typing {
            for (i, keys) in lent.drain(..) {
                self.shortcuts.set_row_data(i, keys);
            }
        } else if lent.is_empty() {
            for i in ["edit.undo", "edit.redo"]
                .into_iter()
                .filter_map(Self::index)
            {
                if let Some(keys) = self.shortcuts.row_data(i) {
                    self.shortcuts.set_row_data(i, slint::Keys::default());
                    lent.push((i, keys));
                }
            }
        }
    }

    /// 換掉選單列上這個指令的快捷鍵（使用者在設定裡改的；`None`＝不指派）。不在選單列的 ID 回 false。
    pub fn set_shortcut(&self, id: &str, keys: Option<slint::Keys>) -> bool {
        Self::index(id).is_some_and(|i| {
            let keys = keys.unwrap_or_default();
            // 正讓給打字的框：記下新的，還回來時用
            if let Some(x) = self.lent.borrow_mut().iter_mut().find(|x| x.0 == i) {
                x.1 = keys;
                return true;
            }
            if self.shortcuts.row_data(i).as_ref() != Some(&keys) {
                self.shortcuts.set_row_data(i, keys);
            }
            true
        })
    }

    fn index(id: &str) -> Option<usize> {
        STUDIO_IDS.iter().position(|i| *i == id)
    }

    /// 程式裡觸發一個指令：和選單被按下同一條路（不在指令表裡回 false）。按鈕、右鍵選單、對話框裡的按鈕都用它；
    /// 開著對話框時照樣做——那時主視窗按不到，會走到這裡的是對話框自己要做的事。
    /// 還在另一個指令的處理裡時（例：存檔 → 沒有工作目錄 → 變更工作目錄），等那一個做完再做：同一個回呼裡再叫一次會被略過。
    pub fn trigger(ui: &crate::StudioWindow, id: &str) -> bool {
        use slint::ComponentHandle;
        let Some(i) = Self::index(id).and_then(|i| i32::try_from(i).ok()) else {
            return false;
        };
        let go = move |ui: &crate::StudioWindow| {
            from_code(|| ui.global::<crate::StudioCommands>().invoke_activated(i));
        };
        if IN_ACTIVATED.with(std::cell::Cell::get) {
            let w = ui.as_weak();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if let Some(ui) = w.upgrade() {
                    go(&ui);
                }
            });
        } else {
            go(ui);
        }
        true
    }

    /// 測試用：照選單列、快捷鍵的那條路（開著對話框時會被擋）。
    pub fn press_menu(ui: &crate::StudioWindow, id: &str) -> bool {
        use slint::ComponentHandle;
        Self::index(id).is_some_and(|i| {
            ui.global::<crate::StudioCommands>()
                .invoke_activated(i32::try_from(i).unwrap_or(-1));
            true
        })
    }

    /// 接在「復原」「重做」後面的步驟名稱。
    pub fn set_step_names(&self, undo: &str, redo: &str) {
        *self.gate.names.borrow_mut() = [undo.into(), redo.into()];
        if self.gate.shut() {
            self.gate.wait();
        } else {
            self.gate.put_names();
        }
    }

    /// 登記做好的指令（出現在選單）。不在指令表裡的 ID 回 false。
    pub fn show(&self, id: &str, on: bool) -> bool {
        Self::index(id).is_some_and(|i| {
            if self.shown.row_data(i) != Some(on) {
                self.shown.set_row_data(i, on);
            }
            true
        })
    }

    /// 這個指令自己的條件成不成立（整批停用的期間照樣記，結束後照它）。
    pub fn enable(&self, id: &str, on: bool) -> bool {
        Self::index(id).is_some_and(|i| {
            self.wanted.borrow_mut()[i] = on;
            self.sync(i);
            true
        })
    }

    /// 整批停用：`on`＝這個原因成立，`hits`＝停用哪些指令（同一個原因每次都要一樣）。每一格都可以叫，沒變時不做事。
    pub fn block(&self, why: Block, on: bool, hits: impl Fn(&str) -> bool) {
        let bit = why as u8;
        let now = self.blocks.get();
        if (now & bit != 0) == on {
            return;
        }
        self.blocks.set(now ^ bit);
        for i in (0..STUDIO_IDS.len()).filter(|i| hits(STUDIO_IDS[*i])) {
            self.blocked.borrow_mut()[i] ^= bit;
            self.sync(i);
        }
    }

    /// 這個指令現在被哪一個原因停用（沒有時 None）；停用的快捷鍵按下去時，狀態列照它說明。
    #[must_use]
    pub fn blocked_by(&self, id: &str) -> Option<Block> {
        let bits = Self::index(id).map_or(0, |i| self.blocked.borrow()[i]);
        [Block::Source, Block::Tapping, Block::Segments]
            .into_iter()
            .find(|b| bits & (*b as u8) != 0)
    }

    fn sync(&self, i: usize) {
        let on = self.wanted.borrow()[i] && self.blocked.borrow()[i] == 0;
        if self.enabled.row_data(i) != Some(on) {
            self.enabled.set_row_data(i, on);
        }
    }
}

fn titles(items: Option<slint::ModelRc<crate::DynItem>>) -> Vec<slint::SharedString> {
    use slint::Model;
    items.map_or_else(Vec::new, |m| m.iter().map(|x| x.title).collect())
}

/// 從選單列、右鍵選單、快捷鍵來的指令：單一視窗（Android）時等這一輪事件做完再做。
///
/// Slint 自己畫的選單在執行一項的時候一直借著選單的內容；這時開對話框要先截一張底圖、會重畫選單列，選單的狀態剛好有變
/// （例：可勾選的項目）就要換掉同一份內容，畫面那條執行緒會中止（Android 平板）。PC 的選單由系統畫，照舊當場做。
fn after_menu(run: impl FnOnce() + 'static) {
    if crate::window_stack::single() && !FROM_CODE.with(std::cell::Cell::get) {
        slint::Timer::single_shot(std::time::Duration::ZERO, run);
    } else {
        run();
    }
}

thread_local! {
    /// 正在從程式裡觸發指令（[`Commands::trigger`]），不是從選單列或快捷鍵來的
    static FROM_CODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 這次的指令沒有做（[`Commands::not_done`]）
    static NOT_DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 還在 `StudioCommands.activated` 的處理裡
    static IN_ACTIVATED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn from_code(f: impl FnOnce()) {
    let before = FROM_CODE.with(|c| c.replace(true));
    f();
    FROM_CODE.with(|c| c.set(before));
}

/// 依序走過每一個選單（含選單列上的八個）：（選單, 它底下的格子，不含分隔線）。
pub fn menus() -> Vec<&'static Menu> {
    fn walk(nodes: &'static [Node], out: &mut Vec<&'static Menu>) {
        for n in nodes {
            if let Node::Menu(m) = n {
                out.push(m);
                walk(m.children, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(MENUBAR, &mut out);
    out
}

/// 照指令 ID 找文字（選單列、右鍵專用、只有快捷鍵的都找）。
#[must_use]
pub fn text_of(id: &str) -> Option<&'static str> {
    MENUBAR
        .iter()
        .chain(menus().into_iter().flat_map(|m| m.children.iter()))
        .filter_map(Node::id_text)
        .chain(CONTEXT_ONLY.iter().copied())
        .chain(KEYBOARD_ONLY.iter().copied())
        .find(|(i, _)| *i == id)
        .map(|(_, t)| match id {
            "help.aboutQt" => "關於 Slint(&Q)",
            "tools.launchLyrics" if cfg!(target_os = "android") => "開啟浮動歌詞(&D)",
            "help.logs" if cfg!(target_os = "android") => "分享記錄檔…(&L)",
            _ => t,
        })
}

/// 選單列頂層的助記符字母（大寫，照介面語言的標題）。主視窗攔 Alt＋字母給面板標籤（PV-502）時，這些留給選單列。
#[must_use]
pub fn menubar_letters() -> String {
    MENUBAR
        .iter()
        .filter_map(|n| match n {
            Node::Menu(m) => mnemonic(&crate::tc("Menu", m.id, m.text)),
            _ => None,
        })
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// 文字裡的助記符（`&` 後面那一個字；`&&` 是字面的 &）。
#[must_use]
pub fn mnemonic(text: &str) -> Option<char> {
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c == '&' {
            match it.next() {
                Some('&') => {}
                other => return other,
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn eight_menus_on_the_bar() {
        assert_eq!(MENUBAR.len(), 8);
        assert!(MENUBAR.iter().all(|n| matches!(n, Node::Menu(_))));
        assert_eq!(text_of("menu.file"), Some("檔案(&F)"));
        assert_eq!(text_of("file.open"), Some("開啟…(&O)"));
        assert_eq!(text_of("edit.copyTimes"), Some("複製時間(&M)"));
        assert_eq!(text_of("context.playHere"), Some("從這裡播放(&P)"));
        assert_eq!(text_of("play.speed.faster"), Some("速度升一級"));
        assert_eq!(text_of("沒有這個"), None);
    }

    #[test]
    fn ids_are_unique() {
        let mut seen = HashSet::new();
        let ids = MENUBAR
            .iter()
            .chain(menus().into_iter().flat_map(|m| m.children.iter()))
            .filter_map(Node::id_text)
            .map(|(i, _)| i)
            .chain(CONTEXT_ONLY.iter().map(|(i, _)| *i))
            .chain(KEYBOARD_ONLY.iter().map(|(i, _)| *i));
        for id in ids {
            assert!(seen.insert(id), "ID 重複：{id}");
        }
    }

    /// 同一層（選單列、每個子選單、右鍵專用）恰好一個助記符、不重複（不分大小寫）；動態子選單由程式填的不在表裡。
    #[test]
    fn mnemonics_unique_per_level() {
        let mut levels: Vec<(&str, Vec<(&str, &str)>)> = vec![
            ("選單列", MENUBAR.iter().filter_map(Node::id_text).collect()),
            ("右鍵專用", CONTEXT_ONLY.to_vec()),
        ];
        for m in menus() {
            levels.push((m.id, m.children.iter().filter_map(Node::id_text).collect()));
        }
        for (level, nodes) in levels {
            let mut used: HashMap<String, &str> = HashMap::new();
            for (id, text) in nodes {
                let k = mnemonic(text).unwrap_or_else(|| panic!("{id}「{text}」沒有助記符"));
                if let Some(prev) = used.insert(k.to_lowercase().collect(), id) {
                    panic!("{level}：{prev} 與 {id} 的助記符都是 {k}");
                }
            }
        }
        assert!(KEYBOARD_ONLY.iter().all(|(_, t)| mnemonic(t).is_none()));
    }

    #[test]
    fn qt_keys_convert() {
        let k = |p: &[&str]| slint::Keys::from_parts(p.iter().copied()).unwrap();
        assert_eq!(qt_keys("Ctrl+Shift+E"), Some(k(&["Control", "Shift", "E"])));
        assert_eq!(qt_keys("Ctrl++"), Some(k(&["Control", "Plus"])));
        assert_eq!(qt_keys("Ctrl+-"), Some(k(&["Control", "HyphenMinus"])));
        assert_eq!(qt_keys(","), Some(k(&["Comma"])));
        assert_eq!(qt_keys("\\"), Some(k(&["BackSlash"])));
        assert_eq!(qt_keys("Shift+F3"), Some(k(&["Shift", "F3"])));
        assert_eq!(qt_keys("Alt+Enter"), Some(k(&["Alt", "Return"])));
        assert_eq!(qt_keys("Ctrl+0"), Some(k(&["Control", "Digit0"])));
        // 多媒體鍵、Shift＋標點（看鍵盤配置）換不過去
        assert_eq!(qt_keys("Media Play"), None);
        assert_eq!(qt_keys("Ctrl+Shift+["), None);
        assert_eq!(menubar_shortcut("file.save"), Some(k(&["Control", "S"])));
        // 指令面範圍的不放選單列
        assert_eq!(
            shortcuts_of("tag.target.line").map(|s| s.0),
            Some(Scope::Surface)
        );
        assert_eq!(menubar_shortcut("tag.target.line"), None);
    }

    /// 快捷鍵表的指令都在指令表裡；全域範圍的每一個都有換得過去的一組；換不過去的固定在這份清單（有變就要看一下）。
    #[test]
    fn shortcut_table_converts() {
        let mut lost = Vec::new();
        for (id, scope, keys) in SHORTCUTS {
            assert!(text_of(id).is_some(), "{id} 不在指令表");
            assert!(!keys.is_empty());
            if *scope == Scope::Global {
                assert!(
                    menubar_shortcut(id).is_some(),
                    "{id} 沒有換得過去的快捷鍵：{keys:?}"
                );
            }
            lost.extend(
                keys.iter()
                    .filter(|k| qt_keys(k).is_none())
                    .map(|k| format!("{id} {k}")),
            );
        }
        // 專用鍵（鍵盤上的「複製」「復原」…）與多媒體鍵：Slint 沒有；Shift＋［／］／，／．：指令面的微調與步距，
        // 由歌詞表、時間軸照實體鍵位處理（不在選單列）
        let want = [
            "edit.copy Copy",
            "edit.cut Cut",
            "edit.find Find",
            "edit.paste Paste",
            "edit.redo Redo",
            "edit.undo Undo",
            "file.close Close",
            "file.new New",
            "file.open Open",
            "file.save Save",
            "file.saveAs Shift+Save",
            "help.contents Help",
            "play.back Shift+,",
            "play.forward Shift+.",
            "play.loop.setA Ctrl+Shift+[",
            "play.loop.setB Ctrl+Shift+]",
            "play.toggle Media Play",
            "play.toggle Toggle Media Play/Pause",
            "tag.groupShift.minus10 Alt+Shift+[",
            "tag.groupShift.plus10 Alt+Shift+]",
            "tag.nudge.minus10 Shift+[",
            "tag.nudge.plus10 Shift+]",
        ];
        assert_eq!(lost, want);
    }

    #[test]
    fn checkable_and_groups() {
        // 每一個可勾選的、互斥群組裡的指令都在指令表；互斥群組裡的都可勾選
        for id in CHECKABLE {
            assert!(text_of(id).is_some(), "{id}");
        }
        for (_, ids) in EXCLUSIVE {
            assert!(ids.len() >= 2);
            for id in *ids {
                assert!(CHECKABLE.contains(id), "{id} 在互斥群組但不能勾");
            }
        }
        assert!(CHECKABLE.contains(&"tag.tapMode"));
        let (optional, speed) = exclusive_group("play.speed.100").expect("播放速度是互斥的一組");
        assert!(!optional && speed.contains(&"play.speed.150"));
        // 規則
        let none = |_: &str| false;
        assert_eq!(toggled("tag.tapMode", none), [("tag.tapMode", true)]);
        assert_eq!(toggled("tag.tapMode", |_| true), [("tag.tapMode", false)]);
        let t = toggled("play.speed.150", |x| x == "play.speed.100");
        assert_eq!(t[0], ("play.speed.150", true));
        assert!(t.contains(&("play.speed.100", false)));
        assert_eq!(
            toggled("play.speed.150", |x| x == "play.speed.150")[0],
            ("play.speed.150", true)
        );
    }

    #[test]
    fn mnemonic_reads_ampersand() {
        assert_eq!(mnemonic("檔案(&F)"), Some('F'));
        // 選單列頂層八個：檔案 編輯 檢視 歌詞 播放 時間標籤 工具 說明
        assert_eq!(menubar_letters(), "FEVLPTOH");
        assert_eq!(mnemonic("A && B(&C)"), Some('C'));
        assert_eq!(mnemonic("速度升一級"), None);
    }
}
