//! 工具 ▸ 鍵盤快捷鍵…（design/dialogs §9、§11 D7；studio-ui §4；settings §8.9 `[shortcuts]`；Qt 版
//! `apps/karastella_studio/shortcuts.py`）。
//!
//! - 依範圍分組：全域、指令面（歌詞表、時間軸）、文字面板、打點模式中（打點鍵）。全部指令都列（沒有快捷鍵的也列）。
//! - 錄製：吃下所有按鍵（包括 Esc、Enter、Tab），錄到一組（修飾鍵＋一個鍵）就結束；「還原這一項」回到錄製前。
//! - 衝突當場寫明（同範圍重複、全域和其他範圍重複、平台保留的組合、打點鍵不能是打點模式中照常要用的鍵、兩個打點鍵一樣）；
//!   有衝突時「確定」停用。
//! - 存法和 Qt 版同一套（兩版共用設定檔）：只存和預設不同的指派，`[shortcuts] "<指令 ID>"` 是可攜寫法的陣列（空陣列＝不指派），
//!   `tap_keys` 是兩個 `{scancode, key, name}`（`key` 是 Qt 的按鍵碼）。套用到主視窗由主視窗做。

use std::collections::{BTreeMap, BTreeSet};

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::{Loaded, Value as SV, store};

use crate::studio_menus::{self, Node, Scope};
use crate::studio_transform::plain;

fn ts(s: &str) -> String {
    crate::tc("Shortcuts", "", s)
}

/// 範圍（清單的分組）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Global,
    Surface,
    Text,
    Tap,
}

impl Group {
    #[must_use]
    pub fn text(self) -> String {
        ts(match self {
            Group::Global => "全域",
            Group::Surface => "指令面（歌詞表、時間軸）",
            Group::Text => "文字面板",
            Group::Tap => "打點模式中",
        })
    }
}

/// 打點鍵：掃描碼（set 1；0＝不知道）、Qt 的按鍵碼、顯示的名字。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapKey {
    pub scancode: i64,
    pub key: i64,
    pub name: String,
}

/// 打點鍵的預設：F、J（Qt 版 `DEFAULT_TAP`）。
#[must_use]
pub fn default_taps() -> Vec<TapKey> {
    vec![
        TapKey {
            scancode: 0x21,
            key: 0x46,
            name: "F".into(),
        },
        TapKey {
            scancode: 0x24,
            key: 0x4A,
            name: "J".into(),
        },
    ]
}

// Qt 的按鍵碼（Qt::Key）
const QK_ESCAPE: i64 = 0x0100_0000;
const QK_TAB: i64 = 0x0100_0001;
const QK_BACKSPACE: i64 = 0x0100_0003;
const QK_RETURN: i64 = 0x0100_0004;
const QK_ENTER: i64 = 0x0100_0005;
const QK_INSERT: i64 = 0x0100_0006;
const QK_DELETE: i64 = 0x0100_0007;
const QK_HOME: i64 = 0x0100_0010;
const QK_END: i64 = 0x0100_0011;
const QK_LEFT: i64 = 0x0100_0012;
const QK_UP: i64 = 0x0100_0013;
const QK_RIGHT: i64 = 0x0100_0014;
const QK_DOWN: i64 = 0x0100_0015;
const QK_PGUP: i64 = 0x0100_0016;
const QK_PGDOWN: i64 = 0x0100_0017;
const QK_F1: i64 = 0x0100_0030;

/// 打點模式中照常可用、不能拿來當打點鍵的鍵（Qt 版 `TAP_RESERVED`）。
const TAP_RESERVED: [i64; 17] = [
    0x20, QK_ESCAPE, QK_LEFT, QK_RIGHT, QK_UP, QK_DOWN, 0x4C, 0x5B, 0x5D, 0x31, 0x32, 0x33, 0x34,
    QK_HOME, QK_RETURN, QK_ENTER, QK_TAB,
];

/// 全部指令（選單列、右鍵專用、只有快捷鍵的），照指令表的順序、不重複。
#[must_use]
pub fn all_ids() -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |id: &'static str, out: &mut Vec<&'static str>| {
        if seen.insert(id) {
            out.push(id);
        }
    };
    for n in studio_menus::MENUBAR.iter().chain(
        studio_menus::menus()
            .into_iter()
            .flat_map(|m| m.children.iter()),
    ) {
        if let Node::Item(id, _) = n {
            push(id, &mut out);
        }
    }
    for (id, _) in studio_menus::CONTEXT_ONLY
        .iter()
        .chain(studio_menus::KEYBOARD_ONLY)
    {
        push(id, &mut out);
    }
    out
}

/// 指令的名字（選單文字拿掉助記符；譯文照 `Menu` 情境、區分註記＝ID）。
#[must_use]
pub fn name_of(id: &str) -> String {
    let src = studio_menus::text_of(id).unwrap_or(id);
    plain(crate::tc("Menu", id, src))
}

/// 指令的範圍（Qt 版匯出的表；預設沒有快捷鍵的算全域，PV-363）。
#[must_use]
pub fn group_of(id: &str) -> Group {
    if id == "lyric.applyText" {
        return Group::Text;
    }
    match studio_menus::shortcuts_of(id) {
        Some((Scope::Surface, _)) => Group::Surface,
        Some((Scope::Text, _)) => Group::Text,
        _ => Group::Global,
    }
}

/// 預設的快捷鍵（Qt 的可攜寫法）。
#[must_use]
pub fn default_keys(id: &str) -> Vec<String> {
    studio_menus::shortcuts_of(id)
        .map(|(_, k)| k.iter().map(|x| (*x).to_string()).collect())
        .unwrap_or_default()
}

/// 可攜寫法拆成（修飾鍵, 鍵）。
fn split(text: &str) -> (Vec<&str>, &str) {
    if text == "+" {
        return (Vec::new(), "+");
    }
    let (mods, key) = if let Some(m) = text.strip_suffix("++") {
        (m, "+")
    } else {
        text.rsplit_once('+').unwrap_or(("", text))
    };
    (mods.split('+').filter(|m| !m.is_empty()).collect(), key)
}

/// 平台保留的組合（studio-ui §4.6）：回說明；不是保留的回 None。
#[must_use]
pub fn reserved_reason(text: &str) -> Option<String> {
    if text.is_empty() || text.contains(", ") {
        return Some(ts("只能指派一組按鍵"));
    }
    let (mods, key) = split(text);
    let has = |m: &str| mods.contains(&m);
    let (ctrl, alt, shift, meta) = (has("Ctrl"), has("Alt"), has("Shift"), has("Meta"));
    if key == "Space" && ctrl && !(alt || shift || meta) {
        return Some(ts("Ctrl+Space 可能與輸入法的切換鍵衝突"));
    }
    if alt
        && !(ctrl || shift || meta)
        && key.len() == 1
        && key.chars().all(|c| c.is_ascii_uppercase())
    {
        return Some(ts("Alt＋字母保留給選單的助記符"));
    }
    if key == "F10" && mods.is_empty() {
        return Some(ts("F10 用來啟動選單列"));
    }
    if ctrl && alt && matches!(key, "Left" | "Right" | "Up" | "Down") {
        return Some(ts("Ctrl+Alt＋方向鍵可能被顯示卡驅動程式用於旋轉螢幕"));
    }
    None
}

/// 衝突：鍵（指令 ID 或 `tap:<序號>`）→ 說明。`names`：說明裡寫對方的名字。
#[must_use]
pub fn conflicts(
    assign: &BTreeMap<String, Vec<String>>,
    taps: &[TapKey],
    names: &BTreeMap<String, String>,
) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut by_key: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, keys) in assign {
        for k in keys {
            by_key.entry(k.as_str()).or_default().push(id.as_str());
            if let Some(why) = reserved_reason(k) {
                out.entry(id.clone())
                    .or_default()
                    .push(ts("{0}：{1}").replace("{0}", k).replace("{1}", &why));
            }
        }
    }
    let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    for (k, ids) in &by_key {
        for a in ids {
            for b in ids {
                if a >= b {
                    continue;
                }
                let (ga, gb) = (group_of(a), group_of(b));
                let (a, b): (&str, &str) = (a, b);
                if ga == gb || ga == Group::Global || gb == Group::Global {
                    let dup = ts("{0} 與「{1}」重複");
                    out.entry((*a).to_string())
                        .or_default()
                        .push(dup.replace("{0}", k).replace("{1}", &name(b)));
                    out.entry((*b).to_string())
                        .or_default()
                        .push(dup.replace("{0}", k).replace("{1}", &name(a)));
                }
            }
        }
    }
    for (i, t) in taps.iter().enumerate() {
        if TAP_RESERVED.contains(&t.key) {
            out.entry(format!("tap:{i}"))
                .or_default()
                .push(ts("打點模式中仍使用此鍵"));
        }
        for (j, o) in taps.iter().enumerate().take(i) {
            if (t.scancode != 0 && t.scancode == o.scancode) || t.key == o.key {
                let same = ts("兩個打點鍵相同");
                out.entry(format!("tap:{i}"))
                    .or_default()
                    .push(same.clone());
                out.entry(format!("tap:{j}")).or_default().push(same);
            }
        }
    }
    out
}

/// 設定裡互相衝突、用了保留組合的改回預設（settings §8.9；Qt 版 `apply_saved`）。回傳改回了幾個。
pub fn settle(assign: &mut BTreeMap<String, Vec<String>>, taps: &mut Vec<TapKey>) -> usize {
    let bad = conflicts(assign, taps, &BTreeMap::new());
    let mut back = 0;
    for key in bad.keys() {
        if key.starts_with("tap:") {
            *taps = default_taps();
            back += 1;
        } else if assign.get(key) != Some(&default_keys(key)) {
            assign.insert(key.clone(), default_keys(key));
            back += 1;
        }
    }
    back
}

/// 設定檔裡的指派（和預設合起來）。
#[must_use]
pub fn load(loaded: Option<&Loaded>) -> (BTreeMap<String, Vec<String>>, Vec<TapKey>) {
    let get = |id: &str| loaded.and_then(|l| l.layer.get(&["shortcuts", id]));
    let mut assign = BTreeMap::new();
    for id in all_ids() {
        let keys = match get(id) {
            Some(SV::List(l)) => l
                .iter()
                .filter_map(|v| match v {
                    SV::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => default_keys(id),
        };
        assign.insert(id.to_string(), keys);
    }
    let mut taps = default_taps();
    if let Some(SV::List(l)) = get("tap_keys")
        && l.len() == 2
    {
        let parsed: Option<Vec<TapKey>> = l
            .iter()
            .map(|t| {
                let SV::Table(m) = t else { return None };
                let SV::Int(key) = m.get("key")? else {
                    return None;
                };
                let scancode = match m.get("scancode") {
                    Some(SV::Int(s)) => *s,
                    _ => 0,
                };
                let name = match m.get("name") {
                    Some(SV::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                Some(TapKey {
                    scancode,
                    key: *key,
                    name,
                })
            })
            .collect();
        if let Some(p) = parsed {
            taps = p;
        }
    }
    (assign, taps)
}

/// 要寫進設定檔的改動：和預設一樣的拿掉，不一樣的寫陣列（Qt 版 `Shortcuts.open` 的存法）。
#[must_use]
pub fn changes(assign: &BTreeMap<String, Vec<String>>, taps: &[TapKey]) -> Vec<Change> {
    let mut out = Vec::new();
    for (id, keys) in assign {
        let value = (*keys != default_keys(id))
            .then(|| SV::List(keys.iter().map(|k| SV::Str(k.clone())).collect()));
        out.push(Change {
            path: vec!["shortcuts".into(), id.clone()],
            value,
        });
    }
    let value = (taps != default_taps().as_slice()).then(|| {
        SV::List(
            taps.iter()
                .map(|t| {
                    SV::Table(
                        [
                            ("scancode".to_string(), SV::Int(t.scancode)),
                            ("key".to_string(), SV::Int(t.key)),
                            ("name".to_string(), SV::Str(t.name.clone())),
                        ]
                        .into_iter()
                        .collect(),
                    )
                })
                .collect(),
        )
    });
    out.push(Change {
        path: vec!["shortcuts".into(), "tap_keys".into()],
        value,
    });
    out
}

/// 按鍵的寫法（方向鍵寫成箭頭；Qt 版 `key_text`）。
#[must_use]
pub fn key_text(portable: &str) -> String {
    let (mods, key) = split(portable);
    let key = match key {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        k => k,
    };
    let mut s: String = mods.iter().map(|m| format!("{m}+")).collect();
    s.push_str(key);
    s
}

/// 打出 `c` 的實體鍵的掃描碼（set 1；0＝不知道）。Slint 的按鍵事件不給掃描碼：Windows 照目前的鍵盤配置反查
/// （`karastella_shell::keyboard`；Dvorak 上 U 在 QWERTY 的 F 那個位置），其他平台照美式鍵盤的位置換（PV-363）。
#[must_use]
pub fn physical_scancode(c: char) -> i64 {
    #[cfg(windows)]
    if let Some(sc) = karastella_shell::keyboard::scancode_of_char(c) {
        return i64::from(sc);
    }
    us_scancode(c.to_ascii_uppercase())
}

/// 美式鍵盤的掃描碼（set 1）：查不到目前的鍵盤配置時的後備（PV-363）。
fn us_scancode(c: char) -> i64 {
    const ROWS: [(&str, i64); 4] = [
        ("1234567890-=", 0x02),
        ("QWERTYUIOP[]", 0x10),
        ("ASDFGHJKL;'`", 0x1E),
        ("ZXCVBNM,./", 0x2C),
    ];
    if c == '\\' {
        return 0x2B;
    }
    if c == ' ' {
        return 0x39;
    }
    for (row, start) in ROWS {
        if let Some(i) = row.chars().position(|x| x == c) {
            return start + i64::try_from(i).unwrap_or(0);
        }
    }
    0
}

/// Slint 按鍵事件的字 → Qt 的鍵名與按鍵碼；修飾鍵本身回 None（還沒錄完）。
#[must_use]
pub fn key_of(text: &str) -> Option<(String, i64)> {
    use slint::platform::Key;
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let named = |k: Key| -> char { k.into() };
    let special: [(char, &str, i64); 15] = [
        (named(Key::Escape), "Esc", QK_ESCAPE),
        (named(Key::Tab), "Tab", QK_TAB),
        (named(Key::Backspace), "Backspace", QK_BACKSPACE),
        (named(Key::Return), "Return", QK_RETURN),
        (named(Key::Insert), "Ins", QK_INSERT),
        (named(Key::Delete), "Del", QK_DELETE),
        (named(Key::Home), "Home", QK_HOME),
        (named(Key::End), "End", QK_END),
        (named(Key::LeftArrow), "Left", QK_LEFT),
        (named(Key::UpArrow), "Up", QK_UP),
        (named(Key::RightArrow), "Right", QK_RIGHT),
        (named(Key::DownArrow), "Down", QK_DOWN),
        (named(Key::PageUp), "PgUp", QK_PGUP),
        (named(Key::PageDown), "PgDown", QK_PGDOWN),
        (named(Key::Space), "Space", 0x20),
    ];
    if let Some((_, n, k)) = special.iter().find(|(ch, _, _)| *ch == c) {
        return Some(((*n).to_string(), *k));
    }
    let fkeys = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    if let Some(i) = fkeys.iter().position(|k| named(*k) == c) {
        let i = i64::try_from(i).unwrap_or(0);
        return Some((format!("F{}", i + 1), QK_F1 + i));
    }
    let modifiers = [
        Key::Shift,
        Key::ShiftR,
        Key::Control,
        Key::ControlR,
        Key::Alt,
        Key::AltGr,
        Key::Meta,
        Key::MetaR,
        Key::CapsLock,
    ];
    if modifiers.iter().any(|k| named(*k) == c) {
        return None;
    }
    // 控制字元與 Slint 其他的特殊鍵（私用區）不錄
    if c.is_control() || (0xF700..=0xF8FF).contains(&u32::from(c)) {
        return None;
    }
    let up = c.to_ascii_uppercase();
    Some((up.to_string(), i64::from(u32::from(up))))
}

/// 錄到一組按鍵 → Qt 的可攜寫法（修飾鍵照 Qt 的順序：Meta、Ctrl、Alt、Shift）。
#[must_use]
pub fn portable(key: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> String {
    let mut s = String::new();
    for (on, m) in [
        (meta, "Meta+"),
        (ctrl, "Ctrl+"),
        (alt, "Alt+"),
        (shift, "Shift+"),
    ] {
        if on {
            s.push_str(m);
        }
    }
    s.push_str(key);
    s
}

// ── 對話框的狀態

/// 清單的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 組標題（不能選）
    pub group: bool,
    /// 指令 ID 或 `tap:<序號>`；組標題是空的
    pub key: String,
    pub name: String,
    pub keys: String,
    pub problem: String,
}

pub struct State {
    pub assign: BTreeMap<String, Vec<String>>,
    pub taps: Vec<TapKey>,
    names: BTreeMap<String, String>,
    pub problems: BTreeMap<String, Vec<String>>,
    /// 選到的那一項（指令 ID 或 `tap:<序號>`）
    pub current: Option<String>,
    /// 錄製中的那一項
    pub recording: Option<String>,
    /// 錄製前的值（還原這一項用）：（鍵, 指派, 打點鍵）
    before: Option<(String, Vec<String>, Option<TapKey>)>,
    pub status: String,
}

impl State {
    #[must_use]
    pub fn new(assign: BTreeMap<String, Vec<String>>, taps: Vec<TapKey>) -> State {
        let names = all_ids()
            .into_iter()
            .map(|id| (id.to_string(), name_of(id)))
            .collect();
        let mut s = State {
            assign,
            taps,
            names,
            problems: BTreeMap::new(),
            current: None,
            recording: None,
            before: None,
            status: String::new(),
        };
        s.refresh();
        s
    }

    fn tap_index(key: &str) -> Option<usize> {
        key.strip_prefix("tap:").and_then(|i| i.parse().ok())
    }

    /// 這一項的按鍵（顯示用）。
    #[must_use]
    pub fn keys_text(&self, key: &str) -> String {
        if let Some(i) = State::tap_index(key) {
            return self.taps.get(i).map(|t| t.name.clone()).unwrap_or_default();
        }
        self.assign
            .get(key)
            .map(|ks| {
                ks.iter()
                    .map(|k| key_text(k))
                    .collect::<Vec<_>>()
                    .join(&ts("、"))
            })
            .unwrap_or_default()
    }

    /// 清單（組標題＋各項；組裡照名字排）。
    #[must_use]
    pub fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        for g in [Group::Global, Group::Surface, Group::Text, Group::Tap] {
            out.push(Row {
                group: true,
                key: String::new(),
                name: g.text(),
                keys: String::new(),
                problem: String::new(),
            });
            let mut items: Vec<(String, String)> = if g == Group::Tap {
                (0..self.taps.len())
                    .map(|i| {
                        (
                            format!("tap:{i}"),
                            ts("打點鍵 {0}（實體鍵位）").replace("{0}", &(i + 1).to_string()),
                        )
                    })
                    .collect()
            } else {
                let mut v: Vec<(String, String)> = self
                    .assign
                    .keys()
                    .filter(|id| group_of(id) == g)
                    .map(|id| {
                        (
                            id.clone(),
                            self.names.get(id).cloned().unwrap_or_else(|| id.clone()),
                        )
                    })
                    .collect();
                v.sort_by(|a, b| a.1.cmp(&b.1));
                v
            };
            for (key, name) in items.drain(..) {
                out.push(Row {
                    group: false,
                    keys: self.keys_text(&key),
                    problem: self
                        .problems
                        .get(&key)
                        .map(|m| m.join(&ts("；")))
                        .unwrap_or_default(),
                    key,
                    name,
                });
            }
        }
        out
    }

    /// 重算衝突與狀態列。
    pub fn refresh(&mut self) {
        self.problems = conflicts(&self.assign, &self.taps, &self.names);
        if !self.problems.is_empty() {
            let names: Vec<String> = self
                .problems
                .keys()
                .map(|k| match State::tap_index(k) {
                    Some(i) => ts("打點鍵 {0}（實體鍵位）").replace("{0}", &(i + 1).to_string()),
                    None => self.names.get(k).cloned().unwrap_or_else(|| k.clone()),
                })
                .collect();
            self.status = ts("按鍵有衝突，請先修正，才能按「確定」：{0}")
                .replace("{0}", &names.join(&ts("、")));
        } else if self.recording.is_none()
            && self
                .status
                .starts_with(&ts("按鍵有衝突，請先修正，才能按「確定」：{0}").replace("{0}", ""))
        {
            self.status.clear();
        }
    }

    #[must_use]
    pub fn ok_enabled(&self) -> bool {
        self.problems.is_empty()
    }

    /// 能按哪幾顆：（錄製, 還原這一項, 清除, 重設為預設）。
    #[must_use]
    pub fn buttons(&self) -> (bool, bool, bool, bool) {
        let cur = self.current.as_deref();
        let is_cmd = cur.is_some_and(|k| !k.starts_with("tap:"));
        let undo = match (&self.before, cur) {
            (Some((k, _, _)), Some(c)) => k.as_str() == c,
            _ => false,
        };
        (cur.is_some(), undo, is_cmd, cur.is_some())
    }

    pub fn select(&mut self, key: Option<String>) {
        self.current = key;
    }

    /// 開始錄製目前那一項。
    pub fn record(&mut self) -> bool {
        let Some(key) = self.current.clone() else {
            return false;
        };
        let tap = State::tap_index(&key).and_then(|i| self.taps.get(i).cloned());
        self.before = Some((
            key.clone(),
            self.assign.get(&key).cloned().unwrap_or_default(),
            tap,
        ));
        self.status = if key.starts_with("tap:") {
            ts("請按下打點時要使用的實體鍵…")
        } else {
            ts("請按下要指派的按鍵（Esc、Enter、Tab 也會錄製）…")
        };
        self.recording = Some(key);
        true
    }

    /// 錄製中按了一個鍵（Slint 的字與修飾鍵）：錄到了回 true（修飾鍵本身不算）。
    pub fn key_pressed(
        &mut self,
        text: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> bool {
        let Some(key) = self.recording.clone() else {
            return false;
        };
        let Some((name, code)) = key_of(text) else {
            return false;
        };
        self.recording = None;
        if let Some(i) = State::tap_index(&key) {
            let c = text.chars().next().unwrap_or(' ');
            let scancode = if name.chars().count() == 1 {
                physical_scancode(c)
            } else if name == "Space" {
                0x39
            } else {
                0
            };
            if let Some(t) = self.taps.get_mut(i) {
                *t = TapKey {
                    scancode,
                    key: code,
                    name,
                };
            }
        } else {
            self.assign
                .insert(key.clone(), vec![portable(&name, ctrl, alt, shift, meta)]);
        }
        self.refresh();
        let kt = self.keys_text(&key);
        if self.problems.is_empty() {
            self.status = ts("已錄製 {0}。如有錯誤，請按「還原這一項」。").replace("{0}", &kt);
        }
        true
    }

    /// 還原這一項（錄製前的值）。
    pub fn undo(&mut self) {
        let Some((key, keys, tap)) = self.before.take() else {
            return;
        };
        match (State::tap_index(&key), tap) {
            (Some(i), Some(t)) => {
                if let Some(x) = self.taps.get_mut(i) {
                    *x = t;
                }
            }
            _ => {
                self.assign.insert(key, keys);
            }
        }
        self.refresh();
    }

    /// 清除（不指派；打點鍵不能清）。
    pub fn clear(&mut self) {
        if let Some(k) = self.current.clone()
            && !k.starts_with("tap:")
        {
            self.assign.insert(k, Vec::new());
            self.refresh();
        }
    }

    /// 重設為預設（這一項）。
    pub fn reset(&mut self) {
        let Some(k) = self.current.clone() else {
            return;
        };
        if let Some(i) = State::tap_index(&k) {
            if let (Some(x), Some(d)) = (self.taps.get_mut(i), default_taps().get(i)) {
                *x = d.clone();
            }
        } else {
            let d = default_keys(&k);
            self.assign.insert(k, d);
        }
        self.refresh();
    }

    /// 全部重設。
    pub fn reset_all(&mut self) {
        for (id, keys) in &mut self.assign {
            *keys = default_keys(id);
        }
        self.taps = default_taps();
        self.refresh();
    }

    /// 寫進設定檔（經核心的設定模組）：只存和預設不同的。
    ///
    /// # Errors
    /// 寫不進去（核心的代碼）。
    pub fn save(&self, dir: &ConfigDir) -> Result<(), String> {
        store::save(dir, &changes(&self.assign, &self.taps)).map_err(|e| e.diagnostic().code)
    }
}

// ── 視窗（Slint）

/// 開對話框要主視窗給的東西。
pub struct Host {
    /// 程式設定資料夾（沒有＝改了只在這次有效）
    pub config: Option<std::rc::Rc<ConfigDir>>,
    /// 按了確定、沒有衝突：（指派, 打點鍵, 存檔的結果：Ok＝存好、Err(代碼)；沒有設定資料夾時 None）。主視窗照它套用與寫狀態列
    #[allow(clippy::type_complexity)]
    pub applied:
        std::rc::Rc<dyn Fn(&BTreeMap<String, Vec<String>>, &[TapKey], Option<Result<(), String>>)>,
}

/// 開著的鍵盤快捷鍵對話框（主視窗留著它，測試指令照它做）。
pub struct Dialog {
    pub dlg: crate::StudioShortcutsDialog,
    pub state: std::rc::Rc<std::cell::RefCell<State>>,
    host: Host,
    /// 畫面上第幾列是哪一項（組標題是空的）
    keys: std::cell::RefCell<Vec<String>>,
}

impl Dialog {
    pub fn refresh(&self) {
        use slint::{ModelRc, VecModel};
        let st = self.state.borrow();
        let rows = st.rows();
        let cur = st.current.clone();
        *self.keys.borrow_mut() = rows.iter().map(|r| r.key.clone()).collect();
        let shown = rows
            .iter()
            .position(|r| !r.group && cur.as_deref() == Some(r.key.as_str()))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1);
        self.dlg.set_rows(ModelRc::new(VecModel::from(
            rows.iter()
                .map(|r| crate::ShortcutRow {
                    group: r.group,
                    name: r.name.clone().into(),
                    keys: r.keys.clone().into(),
                    problem: r.problem.clone().into(),
                    selected: !r.group && cur.as_deref() == Some(r.key.as_str()),
                })
                .collect::<Vec<_>>(),
        )));
        let (rec, undo, clear, reset) = st.buttons();
        self.dlg.set_can_record(rec);
        self.dlg.set_can_undo(undo);
        self.dlg.set_can_clear(clear);
        self.dlg.set_can_reset(reset);
        self.dlg.set_ok_enabled(st.ok_enabled());
        self.dlg.set_recording(st.recording.is_some());
        self.dlg.set_status(st.status.clone().into());
        // 選到的那一行捲進畫面（只在看不到時才捲）
        self.dlg.invoke_show_row(shown);
    }

    /// 確定：沒有衝突才存、交給主視窗套用。回 true＝關掉。
    pub fn ok(&self) -> bool {
        let st = self.state.borrow();
        if !st.ok_enabled() || st.recording.is_some() {
            return false;
        }
        let saved = self.host.config.as_deref().map(|d| st.save(d));
        (self.host.applied)(&st.assign, &st.taps, saved);
        true
    }

    /// 測試指令（`studio --command`）：`shortcuts.select:<指令 ID 或 tap:n>`、`shortcuts.record`、
    /// `shortcuts.key:<字>:<修飾鍵 c a s m 的組合>`（字可以寫 F5、Esc、Tab 等 Slint 的鍵名）、`shortcuts.undo`、`shortcuts.clear`、
    /// `shortcuts.reset`、`shortcuts.resetAll`、`shortcuts.ok`、`shortcuts.cancel`、`shortcuts.dump`（印出有指派或有衝突的項目）。
    pub fn test_command(&self, cmd: &str) -> bool {
        let rest = cmd.strip_prefix("shortcuts.").unwrap_or(cmd);
        if let Some(key) = rest.strip_prefix("select:") {
            let keys = self.keys.borrow().clone();
            match keys.iter().position(|k| k == key) {
                Some(i) => self.dlg.invoke_row_clicked(i32::try_from(i).unwrap_or(-1)),
                None => {
                    println!("測試：快捷鍵找不到 {key}");
                    return false;
                }
            }
        } else if let Some(spec) = rest.strip_prefix("key:") {
            let (k, mods) = spec.rsplit_once(':').unwrap_or((spec, ""));
            let text = named_key(k).map_or_else(|| k.to_string(), |c| c.to_string());
            self.dlg.invoke_key_recorded(
                text.into(),
                mods.contains('c'),
                mods.contains('a'),
                mods.contains('s'),
                mods.contains('m'),
            );
        } else {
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
                    for r in st.rows().iter().filter(|r| !r.group) {
                        let changed = r.key.starts_with("tap:")
                            || st
                                .assign
                                .get(&r.key)
                                .is_some_and(|k| *k != default_keys(&r.key));
                        if changed || !r.problem.is_empty() {
                            println!(
                                "測試：快捷鍵 {}｜{}｜{}｜{}",
                                r.key, r.name, r.keys, r.problem
                            );
                        }
                    }
                    println!(
                        "測試：快捷鍵狀態「{}」（確定：{}）",
                        st.status,
                        st.ok_enabled()
                    );
                }
                _ => return false,
            }
        }
        true
    }
}

/// 測試指令裡的鍵名 → Slint 的字（F1～F12、Esc、Tab、Return、Space、方向鍵）。
fn named_key(name: &str) -> Option<char> {
    use slint::platform::Key;
    let k = match name {
        "Esc" => Key::Escape,
        "Tab" => Key::Tab,
        "Return" => Key::Return,
        "Space" => Key::Space,
        "Left" => Key::LeftArrow,
        "Right" => Key::RightArrow,
        "Up" => Key::UpArrow,
        "Down" => Key::DownArrow,
        "Control" => Key::Control,
        f if f.starts_with('F') && f.len() > 1 => {
            let n: usize = f[1..].parse().ok()?;
            [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
            ]
            .get(n.checked_sub(1)?)
            .copied()?
        }
        _ => return None,
    };
    Some(k.into())
}

/// 對話框的字。
fn texts() -> crate::ShortcutsText {
    crate::ShortcutsText {
        title: ts("鍵盤快捷鍵").into(),
        action: ts("動作").into(),
        keys: ts("按鍵").into(),
        conflict: ts("衝突").into(),
        // 按鈕留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）
        record: ts("錄製(&E)").into(),
        undo: ts("還原這一項(&U)").into(),
        clear: ts("清除(&L)").into(),
        reset: ts("重設為預設(&R)").into(),
        reset_all: ts("全部重設(&A)").into(),
        cancel: ts("取消").into(),
        ok: ts("確定").into(),
    }
}

/// 建對話框、接好回呼（不顯示）。
fn build(host: Host) -> Option<std::rc::Rc<Dialog>> {
    use std::cell::RefCell;
    use std::rc::Rc;
    let dlg = crate::StudioShortcutsDialog::new().ok()?;
    dlg.set_text(texts());
    let loaded = host.config.as_deref().map(store::load);
    let (assign, taps) = load(loaded.as_ref());
    let d = Rc::new(Dialog {
        dlg,
        state: Rc::new(RefCell::new(State::new(assign, taps))),
        host,
        keys: RefCell::new(Vec::new()),
    });
    d.refresh();
    let weak = Rc::downgrade(&d);
    let with = move |f: &dyn Fn(&Dialog)| {
        if let Some(d) = weak.upgrade() {
            f(&d);
        }
    };
    {
        let w = with.clone();
        d.dlg.on_row_clicked(move |i| {
            w(&|d| {
                let key = usize::try_from(i)
                    .ok()
                    .and_then(|i| d.keys.borrow().get(i).cloned())
                    .filter(|k| !k.is_empty());
                d.state.borrow_mut().select(key);
                d.refresh();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_record(move || {
            w(&|d| {
                if d.state.borrow_mut().record() {
                    d.refresh();
                    d.dlg.invoke_focus_recorder();
                }
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_key_recorded(move |text, c, a, s, m| {
            w(&|d| {
                if d.state.borrow_mut().key_pressed(&text, c, a, s, m) {
                    d.refresh();
                }
            });
        });
    }
    for (which, f) in [
        ("undo", State::undo as fn(&mut State)),
        ("clear", State::clear),
        ("reset", State::reset),
        ("resetAll", State::reset_all),
    ] {
        let w = with.clone();
        let run = move || {
            w(&|d| {
                f(&mut d.state.borrow_mut());
                d.refresh();
            });
        };
        match which {
            "undo" => d.dlg.on_undo(run),
            "clear" => d.dlg.on_clear(run),
            "reset" => d.dlg.on_reset(run),
            _ => d.dlg.on_reset_all(run),
        }
    }
    {
        let w = with.clone();
        d.dlg.on_ok(move || {
            w(&|d| {
                if d.ok() {
                    let _ = slint::ComponentHandle::hide(&d.dlg);
                }
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_cancel(move || {
            w(&|d| {
                d.state.borrow_mut().recording = None;
                let _ = slint::ComponentHandle::hide(&d.dlg);
            });
        });
    }
    Some(d)
}

/// 開鍵盤快捷鍵：建好、顯示、拉到最前。
#[must_use]
pub fn open(host: Host) -> Option<std::rc::Rc<Dialog>> {
    use slint::ComponentHandle;
    let d = build(host)?;
    let _ = crate::window_stack::show(&d.dlg);
    crate::raise(d.dlg.window());
    println!("快捷鍵：開");
    Some(d)
}

/// 畫圖用的樣本（`cargo xtask ui-shots`）：預設的指派、選到「存檔」；不顯示。
#[must_use]
pub fn sample() -> Option<std::rc::Rc<Dialog>> {
    let d = build(Host {
        config: None,
        applied: std::rc::Rc::new(
            |_a: &BTreeMap<String, Vec<String>>, _t: &[TapKey], _s: Option<Result<(), String>>| {},
        ),
    })?;
    d.state.borrow_mut().select(Some("file.save".into()));
    d.refresh();
    Some(d)
}

#[cfg(test)]
// 測試只清自己在 target/test-tmp 底下建的設定資料夾（和 settings_ui、welcome 等的測試同一個做法）
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    /// 每個指令的名字都有譯文。只有快捷鍵、不在選單上的指令也要：沒收進字串表的話，其他語言的一覽裡會是中文。
    #[test]
    fn every_command_name_is_in_the_table() {
        for id in all_ids() {
            let src = studio_menus::text_of(id).expect(id);
            assert!(crate::tr_find("Menu", id, src).is_some(), "{id}：{src}");
        }
    }

    fn defaults() -> (BTreeMap<String, Vec<String>>, Vec<TapKey>) {
        load(None)
    }

    #[test]
    fn defaults_have_no_conflicts_and_every_command_is_listed() {
        let (a, t) = defaults();
        let s = State::new(a, t);
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        let rows = s.rows();
        assert_eq!(rows.iter().filter(|r| r.group).count(), 4);
        assert!(
            rows.iter()
                .any(|r| r.key == "file.save" && r.keys.starts_with("Ctrl+S"))
        );
        assert!(rows.iter().any(|r| r.key == "tap:0" && r.keys == "F"));
        // 沒有快捷鍵的指令也列
        assert!(
            rows.iter()
                .filter(|r| !r.group && r.keys.is_empty())
                .count()
                > 10
        );
        // 方向鍵寫成箭頭
        assert_eq!(key_text("Ctrl+Alt+Left"), "Ctrl+Alt+←");
    }

    /// 設定裡兩個指令用同一個鍵：改過的那一個回到預設，沒改過的不動。
    #[test]
    fn conflicting_settings_go_back_to_the_defaults() {
        let (mut assign, mut taps) = defaults();
        assert_eq!(settle(&mut assign, &mut taps), 0);
        let (taken, other) = {
            let mut with_keys = assign
                .iter()
                .filter(|(id, keys)| !keys.is_empty() && group_of(id) == Group::Global);
            let (a, b) = (with_keys.next().unwrap(), with_keys.next().unwrap());
            ((a.0.clone(), a.1.clone()), b.0.clone())
        };
        assign.insert(other.clone(), taken.1.clone());
        taps[1] = taps[0].clone();
        assert!(settle(&mut assign, &mut taps) >= 2);
        assert_eq!(assign[&other], default_keys(&other));
        assert_eq!(assign[&taken.0], taken.1);
        assert_eq!(taps, default_taps());
        assert!(conflicts(&assign, &taps, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn reserved_combinations() {
        assert!(reserved_reason("Ctrl+Space").is_some());
        assert!(reserved_reason("Alt+K").is_some());
        assert!(reserved_reason("Alt+Shift+K").is_none());
        assert!(reserved_reason("F10").is_some());
        assert!(reserved_reason("Shift+F10").is_none());
        assert!(reserved_reason("Ctrl+Alt+Up").is_some());
        assert!(reserved_reason("Ctrl+S").is_none());
    }

    #[test]
    fn duplicates_in_the_same_scope_or_with_global_conflict() {
        let (mut a, t) = defaults();
        // 全域的存檔改成 M（指令面的合併單位）：衝突
        a.insert("file.save".into(), vec!["M".into()]);
        let s = State::new(a, t.clone());
        assert!(s.problems.contains_key("file.save") && s.problems.contains_key("lyric.seg.merge"));
        assert!(!s.ok_enabled());
        // 文字面板和指令面同一個鍵：不衝突（Ctrl+Return 本來就兩邊都有）
        let s = State::new(defaults().0, t.clone());
        assert!(!s.problems.contains_key("lyric.applyText"));
        // 打點鍵：不能是空白鍵、兩個不能一樣
        let mut taps = t;
        taps[0] = TapKey {
            scancode: 0x39,
            key: 0x20,
            name: "Space".into(),
        };
        taps[1] = taps[0].clone();
        let s = State::new(defaults().0, taps);
        let p0 = s.problems.get("tap:0").unwrap().join("|");
        assert!(p0.contains(&ts("打點模式中仍使用此鍵")) && p0.contains(&ts("兩個打點鍵相同")));
    }

    #[test]
    fn recording_undo_clear_reset() {
        let (a, t) = defaults();
        let mut s = State::new(a, t);
        s.select(Some("file.save".into()));
        assert!(s.record());
        // 修飾鍵本身不算
        assert!(!s.key_pressed(
            &char::from(slint::platform::Key::Control).to_string(),
            true,
            false,
            false,
            false
        ));
        assert!(s.key_pressed("k", true, false, true, false));
        assert_eq!(s.assign["file.save"], vec!["Ctrl+Shift+K".to_string()]);
        assert!(s.buttons().1);
        s.undo();
        assert_eq!(s.assign["file.save"], default_keys("file.save"));
        s.clear();
        assert!(s.assign["file.save"].is_empty());
        s.reset();
        assert_eq!(s.assign["file.save"], default_keys("file.save"));
        // 打點鍵：錄到 G（美式鍵盤的掃描碼 0x22）
        s.select(Some("tap:0".into()));
        s.record();
        assert!(s.key_pressed("g", false, false, false, false));
        assert_eq!(
            s.taps[0],
            TapKey {
                scancode: 0x22,
                key: 0x47,
                name: "G".into()
            }
        );
        // Esc、F5 也錄得到
        s.select(Some("help.contents".into()));
        s.record();
        assert!(s.key_pressed(
            &char::from(slint::platform::Key::F5).to_string(),
            false,
            false,
            false,
            false
        ));
        assert_eq!(s.assign["help.contents"], vec!["F5".to_string()]);
        s.reset_all();
        assert_eq!(s.taps, default_taps());
        assert_eq!(s.assign["help.contents"], default_keys("help.contents"));
    }

    #[test]
    fn only_differences_are_written_and_read_back() {
        let (mut a, mut t) = defaults();
        a.insert("file.save".into(), vec!["Ctrl+Shift+K".into()]);
        a.insert("file.open".into(), Vec::new());
        t[1] = TapKey {
            scancode: 0x25,
            key: 0x4B,
            name: "K".into(),
        };
        let ch = changes(&a, &t);
        let set: Vec<&Change> = ch.iter().filter(|c| c.value.is_some()).collect();
        assert_eq!(set.len(), 3, "{set:?}");
        for c in &ch {
            assert!(store::valid_change(c), "核心不收：{c:?}");
        }
        // 寫成設定檔再讀回
        // 測試用的設定資料夾放在工作區的 target/ 底下（不寫系統的暫存資料夾）
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("shortcuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cd = ConfigDir::open(&dir, true).unwrap();
        store::save(&cd, &ch).unwrap();
        let (a2, t2) = load(Some(&store::load(&cd)));
        assert_eq!(a2["file.save"], vec!["Ctrl+Shift+K".to_string()]);
        assert!(a2["file.open"].is_empty());
        assert_eq!(a2["edit.copy"], default_keys("edit.copy"));
        assert_eq!(t2[1].name, "K");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ── 主視窗的指令面與打點鍵（Qt 版 shortcuts.py 的 apply：指令面範圍、打點鍵）

/// 打出 `c` 的那個鍵不按 Shift 時的字（「<」→「,」、「{」→「[」）：Windows 照目前的鍵盤配置，查不到與其他平台照美式鍵盤。
#[must_use]
pub fn unshifted(c: char) -> Option<char> {
    #[cfg(windows)]
    if let Some(b) = karastella_shell::keyboard::base_char(c) {
        return Some(b);
    }
    us_unshifted(c)
}

/// 美式鍵盤上按著 Shift 打出 `c` 的那個鍵，本來是哪個字。
fn us_unshifted(c: char) -> Option<char> {
    const UP: &str = "!@#$%^&*()_+{}|:\"<>?~";
    const DOWN: &str = "1234567890-=[]\\;',./`";
    UP.chars()
        .position(|x| x == c)
        .and_then(|i| DOWN.chars().nth(i))
}

/// 按住時跟著鍵盤重複做的指令：移動、延伸選取、微調、倒退前進、捲動、速度；其他的（切換、分割、合併…）按住只做一次。
#[must_use]
pub fn repeats(id: &str) -> bool {
    const HEADS: [&str; 4] = [
        "tag.extend.",
        "tag.nudge.",
        "tag.groupShift.",
        "view.timeline.scroll.",
    ];
    HEADS.iter().any(|h| id.starts_with(h))
        || matches!(
            id,
            "tag.prevUnit"
                | "tag.nextUnit"
                | "tag.prevLine"
                | "tag.nextLine"
                | "play.back"
                | "play.forward"
                | "play.speed.slower"
                | "play.speed.faster"
        )
}

/// 快速打點開著時，打點面的按鍵以外還用得到的指令（其他的不作用，免得在看不見的編輯器上開東西；Qt 版 `quicktap.KEYS`）。
pub const QUICK: [&str; 10] = [
    "file.save",
    "edit.undo",
    "edit.redo",
    "play.toggle",
    "play.volume.up",
    "play.volume.down",
    "play.volume.mute",
    "play.calibrate",
    "tag.tapMode",
    "tag.quickTap",
];

/// 指令面（歌詞表、時間軸）的按鍵表與打點鍵：照目前的指派，主視窗開時與「鍵盤快捷鍵…」確定之後重建。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurfaceKeys {
    /// 一組鍵（Qt 的可攜寫法）→ 指令
    keys: BTreeMap<String, &'static str>,
    /// 整個主視窗有效、選單列攔不到的（第二組按鍵與選單寫不出來的）：一組鍵 → 指令
    window: BTreeMap<String, &'static str>,
    /// 選單列攔下的第一組：一組鍵 → 指令。指令整批停用的期間選單列不攔，按下去時照它在狀態列說明
    first: BTreeMap<String, &'static str>,
    /// 快速打點開著時用得到的（[`QUICK`]；選單列收起來，連第一組也要自己看）：一組鍵 → 指令
    quick: BTreeMap<String, &'static str>,
    /// 打點鍵的（掃描碼, Qt 的按鍵碼）
    taps: Vec<(i64, i64)>,
    /// 打點鍵的名字（打點區上寫的）
    pub tap_names: Vec<String>,
    /// 目前的指派（提示上寫快捷鍵用）
    pub assign: BTreeMap<String, Vec<String>>,
}

impl SurfaceKeys {
    /// 這個指令目前的第一組快捷鍵（畫面上的寫法）；沒有指派時「—」。
    #[must_use]
    pub fn first_key(&self, id: &str) -> String {
        self.assign
            .get(id)
            .and_then(|v| v.iter().find(|k| !k.is_empty()))
            .map_or_else(|| "—".to_string(), |k| key_text(k))
    }

    #[must_use]
    pub fn new(assign: &BTreeMap<String, Vec<String>>, taps: &[TapKey]) -> SurfaceKeys {
        let mut out = SurfaceKeys {
            assign: assign.clone(),
            taps: taps.iter().map(|t| (t.scancode, t.key)).collect(),
            tap_names: taps.iter().map(|t| t.name.clone()).collect(),
            ..SurfaceKeys::default()
        };
        // 數字鍵盤的 Enter 和主鍵盤的是同一個鍵（Slint 給的字分不出來）
        let same_enter = |k: &str| match k.strip_suffix("Enter") {
            Some(m) if m.is_empty() || m.ends_with('+') => format!("{m}Return"),
            _ => k.to_string(),
        };
        for id in all_ids() {
            let keys = assign.get(id).into_iter().flatten();
            match group_of(id) {
                Group::Surface => {
                    for k in keys {
                        out.keys.entry(same_enter(k)).or_insert(id);
                    }
                }
                Group::Global => {
                    // 選單列攔下的是第一組（studio_menus::menubar_shortcut、studio_app::apply_shortcuts）
                    for (i, k) in keys.enumerate() {
                        let own = i > 0 || studio_menus::qt_keys(k).is_none();
                        let map = if own { &mut out.window } else { &mut out.first };
                        map.entry(same_enter(k)).or_insert(id);
                    }
                }
                Group::Text | Group::Tap => {}
            }
        }
        for id in QUICK {
            for k in assign.get(id).into_iter().flatten() {
                out.quick.entry(same_enter(k)).or_insert(id);
            }
        }
        out
    }

    /// 快速打點開著時的全域快捷鍵（儲存、復原、重做、音量…）。
    #[must_use]
    pub fn lookup_quick(
        &self,
        text: &str,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> Option<&'static str> {
        find_key(&self.quick, text, shift, ctrl, alt, unshifted)
    }

    /// 指令面上的一次按鍵（Slint 的字與修飾鍵）是哪個指令；沒有指派時 None。
    #[must_use]
    pub fn lookup(&self, text: &str, shift: bool, ctrl: bool, alt: bool) -> Option<&'static str> {
        find_key(&self.keys, text, shift, ctrl, alt, unshifted).or_else(|| {
            let plain = !shift && !ctrl && !alt;
            physical_target(&self.keys, text, physical_scancode).filter(|_| plain)
        })
    }

    /// 焦點在別的地方時，選單列攔不到的全域快捷鍵（Ctrl+W 是「關閉」的第二組、Alt+Enter 是「全螢幕」的第二組…）。
    #[must_use]
    pub fn lookup_window(
        &self,
        text: &str,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> Option<&'static str> {
        find_key(&self.window, text, shift, ctrl, alt, unshifted).or_else(|| {
            let plain = !shift && !ctrl && !alt;
            physical_target(&self.window, text, physical_scancode).filter(|_| plain)
        })
    }

    /// 選單列平常攔下的第一組全域快捷鍵。
    #[must_use]
    pub fn lookup_first(
        &self,
        text: &str,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> Option<&'static str> {
        find_key(&self.first, text, shift, ctrl, alt, unshifted)
    }

    /// 是不是打點鍵：照實體鍵位（掃描碼）比，和 Qt 版一樣——Dvorak 上 QWERTY 的 F、J 那兩個位置打出 U、H 仍是打點鍵，
    /// 寫著 F 的那個鍵不是。打點鍵或這次的鍵不知道掃描碼時照按鍵碼比（字母不分大小寫）。
    #[must_use]
    pub fn is_tap(&self, text: &str) -> bool {
        self.is_tap_with(text, physical_scancode)
    }

    /// [`Self::is_tap`]，字 → 掃描碼的查法由呼叫端給（測試用來模擬別的鍵盤配置）。
    #[must_use]
    pub fn is_tap_with(&self, text: &str, scancode_of: impl Fn(char) -> i64) -> bool {
        let Some((_, k)) = key_of(text) else {
            return false;
        };
        let mut chars = text.chars();
        let sc = match (chars.next(), chars.next()) {
            (Some(c), None) => scancode_of(c),
            _ => 0,
        };
        self.taps.iter().any(|&(tsc, tk)| {
            if tsc != 0 && sc != 0 {
                tsc == sc
            } else {
                tk == k
            }
        })
    }
}

/// 打點對象 1～5 照實體鍵位（studio-ui §1.5、§4.4）：有的鍵盤配置（例：法文）數字鍵不按 Shift 打出的是符號，
/// 照字找不到時看它是不是數字列的那個鍵。只用在打點對象，而且要還是原本那個數字鍵（改派過的照你改的字）。
fn physical_target(
    keys: &BTreeMap<String, &'static str>,
    text: &str,
    scancode_of: impl Fn(char) -> i64,
) -> Option<&'static str> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if c.is_alphanumeric() || c.is_control() || c == ' ' {
        return None;
    }
    let n = scancode_of(c) - 1;
    (1..=5)
        .contains(&n)
        .then(|| keys.get(&n.to_string()).copied())
        .flatten()
        .filter(|id| id.starts_with("tag.target."))
}

/// 按鍵表裡找一次按鍵：照字找；按著 Shift 的標點、數字送出的是上面那個字（「Shift+[」送出「{」），換回那個鍵本來的字再找。
fn find_key(
    keys: &BTreeMap<String, &'static str>,
    text: &str,
    shift: bool,
    ctrl: bool,
    alt: bool,
    base: impl Fn(char) -> Option<char>,
) -> Option<&'static str> {
    let (key, _) = key_of(text)?;
    if let Some(id) = keys.get(&portable(&key, ctrl, alt, shift, false)) {
        return Some(id);
    }
    let c = base(text.chars().next().filter(|_| shift)?)?;
    keys.get(&portable(
        &c.to_uppercase().to_string(),
        ctrl,
        alt,
        true,
        false,
    ))
    .copied()
}

#[cfg(test)]
mod surface_tests {
    use super::*;

    fn defaults() -> BTreeMap<String, Vec<String>> {
        all_ids()
            .into_iter()
            .map(|id| (id.to_string(), default_keys(id)))
            .collect()
    }

    /// 一組鍵（Qt 的可攜寫法）在美式鍵盤上按下去，Slint 給的（字, Shift, Ctrl, Alt）；多媒體鍵沒有字，是 None。
    fn pressed(keys: &str) -> Option<(String, bool, bool, bool)> {
        use slint::platform::Key;
        let (mods, key) = split(keys);
        let (shift, ctrl, alt) = (
            mods.contains(&"Shift"),
            mods.contains(&"Ctrl"),
            mods.contains(&"Alt"),
        );
        let named = |k: Key| char::from(k).to_string();
        let text = match key {
            "Return" | "Enter" => named(Key::Return),
            "Backspace" => named(Key::Backspace),
            "Space" => " ".into(),
            "Del" => named(Key::Delete),
            "Ins" => named(Key::Insert),
            "Home" => named(Key::Home),
            "End" => named(Key::End),
            "PgUp" => named(Key::PageUp),
            "PgDown" => named(Key::PageDown),
            "Left" => named(Key::LeftArrow),
            "Right" => named(Key::RightArrow),
            "Up" => named(Key::UpArrow),
            "Down" => named(Key::DownArrow),
            "F2" => named(Key::F2),
            "F3" => named(Key::F3),
            "F7" => named(Key::F7),
            "F8" => named(Key::F8),
            k if k.chars().count() == 1 => {
                let c = k.chars().next()?;
                let up = "!@#$%^&*()_+{}|:\"<>?~"
                    .chars()
                    .find(|u| us_unshifted(*u) == Some(c));
                match up {
                    Some(u) if shift => u.to_string(),
                    _ if shift => c.to_uppercase().to_string(),
                    _ => c.to_lowercase().to_string(),
                }
            }
            _ => return None,
        };
        Some((text, shift, ctrl, alt))
    }

    /// 快捷鍵表上每一個指令面的按鍵，按下去都真的找得到那個指令（美式鍵盤）——只登記在「鍵盤快捷鍵…」的清單、
    /// 按了卻沒反應的，這裡就會抓到。
    #[test]
    fn every_surface_shortcut_is_reachable() {
        let sk = SurfaceKeys::new(&defaults(), &default_taps());
        let mut n = 0;
        for (id, scope, keys) in studio_menus::SHORTCUTS {
            if *scope != Scope::Surface {
                continue;
            }
            for k in *keys {
                let Some((text, shift, ctrl, alt)) = pressed(k) else {
                    continue;
                };
                assert_eq!(
                    find_key(&sk.keys, &text, shift, ctrl, alt, us_unshifted),
                    Some(*id),
                    "{k}"
                );
                n += 1;
            }
        }
        assert!(n > 80, "只比了 {n} 組");
    }

    /// 選單列只攔得到第一組：其餘的（與選單寫不出來的）都在主視窗自己的表裡。
    #[test]
    fn every_other_window_shortcut_is_reachable() {
        let sk = SurfaceKeys::new(&defaults(), &default_taps());
        let find = |k: &str| {
            let (text, shift, ctrl, alt) = pressed(k)?;
            find_key(&sk.window, &text, shift, ctrl, alt, us_unshifted)
        };
        for (keys, id) in [
            ("Ctrl+W", "file.close"),
            ("Ctrl+J", "edit.goto"),
            ("Ctrl+Shift+G", "edit.findPrev"),
            ("Ctrl+Shift+Z", "edit.redo"),
            ("Ctrl+=", "view.zoom.in"),
            ("Alt+Return", "view.fullScreen"),
            ("Alt+PgDown", "tools.validate.next"),
            ("Alt+PgUp", "tools.validate.prev"),
            ("Ctrl+Shift+Y", "tools.validate.now"),
        ] {
            assert_eq!(find(keys), Some(id), "{keys}");
        }
        assert_eq!(find("Ctrl+S"), None, "第一組由選單列攔下");
        let (text, shift, ctrl, alt) = pressed("Ctrl+O").expect("認得");
        assert_eq!(sk.lookup_first(&text, shift, ctrl, alt), Some("file.open"));
        for (id, scope, keys) in studio_menus::SHORTCUTS {
            if *scope == Scope::Global {
                for k in &keys[1..] {
                    if pressed(k).is_some() {
                        assert_eq!(find(k), Some(*id), "{k}");
                    }
                }
            }
        }
    }

    #[test]
    fn surface_keys_follow_the_assignment() {
        let mut assign = defaults();
        // 沒改：均分是 D、合併是 M；打點鍵 F、J
        let sk = SurfaceKeys::new(&assign, &default_taps());
        assert_eq!(sk.lookup("d", false, false, false), Some("tag.distribute"));
        assert_eq!(sk.lookup("k", false, false, false), None);
        assert!(sk.is_tap("f") && sk.is_tap("J") && !sk.is_tap("k"));
        // 均分改成 Ctrl+D、合併改成 D：D 照合併，原本合併的 M 不做事，Ctrl+D 照均分
        assign.insert("tag.distribute".into(), vec!["Ctrl+D".into()]);
        assign.insert("lyric.seg.merge".into(), vec!["D".into()]);
        let mut taps = default_taps();
        taps[1] = TapKey {
            scancode: 0x25,
            key: 0x4B,
            name: "K".into(),
        };
        let sk = SurfaceKeys::new(&assign, &taps);
        assert_eq!(sk.lookup("d", false, false, false), Some("lyric.seg.merge"));
        assert_eq!(sk.lookup("d", false, true, false), Some("tag.distribute"));
        assert_eq!(sk.lookup("m", false, false, false), None);
        assert_eq!(sk.lookup("s", false, false, false), Some("lyric.seg.split"));
        assert!(sk.is_tap("k") && !sk.is_tap("j"));
        // 不指派（空陣列）：原本的鍵不做事
        assign.insert("tag.clear".into(), Vec::new());
        let sk = SurfaceKeys::new(&assign, &taps);
        let bs: char = slint::platform::Key::Backspace.into();
        assert_eq!(sk.lookup(&bs.to_string(), false, false, false), None);
    }

    /// 三種鍵盤配置的打點鍵（和 Qt 版 apps/tests/test_keyboard_layouts.py 同一份表）：
    /// 不安裝鍵盤配置，用「這個配置上打出這個字的是哪個實體鍵」的對照模擬。
    #[test]
    fn tap_keys_follow_the_physical_position_on_three_layouts() {
        let mut assign = BTreeMap::new();
        for id in all_ids() {
            assign.insert(id.to_string(), default_keys(id));
        }
        let sk = SurfaceKeys::new(&assign, &default_taps());
        // （配置, [(字, 實體鍵的掃描碼, 是不是打點鍵)]）
        type Layout = (&'static str, [(char, i64, bool); 4]);
        let layouts: [Layout; 3] = [
            (
                "dvorak",
                [
                    ('u', 0x21, true),
                    ('h', 0x24, true),
                    ('f', 0x15, false),
                    ('d', 0x23, false),
                ],
            ),
            (
                "azerty",
                [
                    ('f', 0x21, true),
                    ('j', 0x24, true),
                    ('a', 0x10, false),
                    ('q', 0x1E, false),
                ],
            ),
            (
                "jis",
                [
                    ('f', 0x21, true),
                    ('j', 0x24, true),
                    ('a', 0x1E, false),
                    ('k', 0x25, false),
                ],
            ),
        ];
        for (name, keys) in layouts {
            let map = move |c: char| keys.iter().find(|k| k.0 == c).map_or(0, |k| k.1);
            for (c, _, expect) in keys {
                assert_eq!(sk.is_tap_with(&c.to_string(), map), expect, "{name} {c}");
            }
        }
        // 不知道掃描碼時照字比
        assert!(sk.is_tap_with("f", |_| 0) && !sk.is_tap_with("u", |_| 0));
    }

    #[cfg(windows)]
    #[test]
    fn tap_targets_follow_the_physical_digit_row() {
        let keys: BTreeMap<String, &'static str> = [
            ("1".to_string(), "tag.target.line"),
            ("2".to_string(), "tag.target.word"),
            ("6".to_string(), "edit.copy"),
        ]
        .into();
        // 法文配置：數字列不按 Shift 打出 & é " ' (
        let azerty = |c: char| match c {
            '&' => 0x02,
            'é' => 0x03,
            '"' => 0x04,
            '-' => 0x07,
            _ => 0,
        };
        assert_eq!(physical_target(&keys, "&", azerty), Some("tag.target.line"));
        // 沒有指派的數字、不是打點對象的指令、鍵盤上沒有的字：不管
        assert_eq!(physical_target(&keys, "\"", azerty), None);
        assert_eq!(physical_target(&keys, "-", azerty), None);
        assert_eq!(physical_target(&keys, "＆", azerty), None);
        // 改派過（1 不再是打點對象）：照你改的
        let moved: BTreeMap<String, &'static str> = [("1".to_string(), "edit.copy")].into();
        assert_eq!(physical_target(&moved, "&", azerty), None);
    }

    #[test]
    fn physical_scancode_uses_the_current_layout() {
        // 不假設這台的配置：空白一定在 0x39；鍵盤上沒有的字回美式後備（0）
        assert_eq!(physical_scancode(' '), 0x39);
        assert_eq!(physical_scancode('言'), 0);
        assert_ne!(physical_scancode('f'), 0);
    }
}
