//! 設定頁的遙控器與方向鍵（Android TV 的慣例）。設定頁嵌在主畫面裡（`ui/settings_host.slint`）。
//!
//! 和播放器（`player_focus`）同一個做法：框停在哪裡由這裡記，不用 Slint 真正的鍵盤焦點——走到輸入框就會跳出
//! 螢幕鍵盤。只有兩個例外：分類清單自己收上、下，文字框按了確定才拿到焦點。
//!
//! - 上／下：換一站，到頭停住；停用的欄位、只有文字的列不停。最後是「確定」「取消」。
//! - 左／右：內容與分類清單之間、「取消」與「確定」之間。
//! - 確定：勾選切換；下拉與清單的一列叫出選單卡；數字進入編輯；文字框開始打字。
//! - 返回：選單卡收掉；編輯中的值還原；都沒有時不處理（設定頁照「取消」關掉）。

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::{LyricsView, SField, SRow, SettingsHost};

/// 一個欄位裡的哪一站。
pub mod part {
    /// 欄位本身（清單類的是標題列）
    pub const MAIN: i32 = 0;
    /// 外框、陰影那一列的色碼
    pub const COLOR: i32 = 1;
    /// 清單下面的「新增」（演唱者顏色是名字框）
    pub const ADD: i32 = 50;
    /// 清除前的確認：清除、取消
    pub const YES: i32 = 60;
    pub const NO: i32 = 61;
    /// 字型清單是空的：停在「系統預設」那一列（和右鍵選單的「沒有選到哪一列」同一份）
    pub const EMPTY: i32 = LINE - 1;
    /// 右邊的 ↺
    pub const RESET: i32 = 90;
    /// 清單的第幾列（加上列號）
    pub const LINE: i32 = 100;
}

/// 交給畫面的位置（`SettingsHost.dp-idx`）：不在欄位上時。
const AT_PAGES: i32 = -1;
const AT_OK: i32 = -2;
const AT_CANCEL: i32 = -3;

/// `key` 的結果（畫面照它決定真正的焦點放哪）。
pub mod out {
    /// 不處理
    pub const PASS: i32 = 0;
    /// 吃掉了；焦點放在頁面
    pub const TAKEN: i32 = 1;
    /// 吃掉了；焦點放回分類清單
    pub const PAGES: i32 = 2;
    /// 吃掉了；焦點不動（文字框、蓋上來的視窗自己拿）
    pub const TYPING: i32 = 3;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    #[default]
    Pages,
    Stop(i32, i32),
    Ok,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
}

/// 選單卡選了一項之後做什麼。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    /// 下拉的欄位；`role`＝「字型與語系」頁的角色
    Choice { idx: i32, role: bool },
    /// 清單的一列：每一項的指令（和右鍵選單同一份）
    Command {
        idx: i32,
        line: i32,
        ids: Vec<SharedString>,
    },
    /// 演唱者的一列：改顏色、移除
    Singer { idx: i32, line: i32 },
    /// 選一個字型：加在後面，或換掉第幾個
    Font { idx: i32, replace: Option<i32> },
}

#[derive(Debug)]
struct Card {
    pick: Pick,
    count: usize,
    cur: usize,
}

/// 編輯中的數字：哪一個欄位、目前的值、按住了幾次、動過沒有。
#[derive(Clone, Copy, Debug)]
struct Number {
    idx: i32,
    cur: i32,
    held: u32,
    moved: bool,
}

#[derive(Debug, Default)]
struct Nav {
    at: At,
    /// 上一次停在第幾站：那一站不見了（移除、收合）時停在差不多的地方
    order: usize,
    /// 從分類清單進內容時回到哪一站（換頁就忘記）
    back_to: Option<(i32, i32, i32)>,
    card: Option<Card>,
    number: Option<Number>,
    /// 在文字框裡打字
    typing: bool,
    /// 上一次處理時在第幾頁：手指換了分類就不再編輯舊的那一格
    page: i32,
    /// 原來那一站不見了、框換到了別種東西上：下一次的確定只認框，不執行（免得連按兩下就按到「全部改回」）
    landed: bool,
    /// 框換了位置：畫面跟著捲過去（列重建時，一開始就有框的那一站不會自己捲）
    jumped: bool,
}

thread_local! {
    static NAV: std::cell::RefCell<Nav> = std::cell::RefCell::default();
}

/// 這一頁停得到的地方，由上往下。
fn stops(rows: &ModelRc<SRow>, confirm: i32) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for f in rows.iter().flat_map(|r| r.items.iter().collect::<Vec<_>>()) {
        let lines = |n: usize| (0..i32::try_from(n).unwrap_or(0)).map(|k| part::LINE + k);
        match f.kind {
            0 | 14 if f.enabled && f.options.row_count() > 0 => v.push((f.idx, part::MAIN)),
            1 | 2 | 7 | 10 | 13 if f.enabled => v.push((f.idx, part::MAIN)),
            12 => {
                v.push((f.idx, part::MAIN));
                if f.checked {
                    v.push((f.idx, part::COLOR));
                }
            }
            9 if confirm == f.idx => v.extend([(f.idx, part::YES), (f.idx, part::NO)]),
            9 if f.enabled => v.push((f.idx, part::MAIN)),
            15 => v.push((f.idx, part::MAIN)),
            11 => {
                v.push((f.idx, part::MAIN));
                if f.open {
                    v.extend(lines(f.folders.row_count()).map(|s| (f.idx, s)));
                    if f.folders.row_count() == 0 {
                        v.push((f.idx, part::EMPTY));
                    }
                }
            }
            6 => v.extend(lines(f.folders.row_count()).map(|s| (f.idx, s))),
            5 => {
                v.extend(lines(f.folders.row_count()).map(|s| (f.idx, s)));
                v.push((f.idx, part::ADD));
            }
            19 => {
                v.extend(lines(f.singers.row_count()).map(|s| (f.idx, s)));
                v.push((f.idx, part::ADD));
            }
            // 總覽：只有你設過的那幾列有事可做
            20 => v.extend(
                lines(f.table.row_count())
                    .zip(f.table.iter())
                    .filter(|(_, r)| r.mine)
                    .map(|(s, _)| (f.idx, s)),
            ),
            _ => {}
        }
        if f.resettable && !f.state.is_empty() {
            v.push((f.idx, part::RESET));
        }
    }
    v
}

fn field(rows: &ModelRc<SRow>, idx: i32) -> Option<SField> {
    rows.iter()
        .find_map(|r| r.items.iter().find(|f| f.idx == idx))
}

/// 按住越久一次加減越多：前面一格一格，之後 5、再之後 10。
fn stride(held: u32) -> i32 {
    match held {
        0..=8 => 1,
        9..=20 => 5,
        _ => 10,
    }
}

/// 選單的字拿掉助記符（「上移(&U)」→「上移」）。
fn plain(s: &str) -> SharedString {
    match s.find("(&") {
        Some(i) => format!("{}{}", &s[..i], s[i..].split_once(')').map_or("", |x| x.1)).into(),
        None => s.replace('&', "").into(),
    }
}

fn parse(text: &str) -> Option<Key> {
    use slint::platform::Key as K;
    [
        (K::UpArrow, Key::Up),
        (K::DownArrow, Key::Down),
        (K::LeftArrow, Key::Left),
        (K::RightArrow, Key::Right),
        (K::Return, Key::Ok),
        (K::Back, Key::Back),
        (K::Escape, Key::Back),
    ]
    .into_iter()
    .find(|(k, _)| SharedString::from(*k).as_str() == text)
    .map(|x| x.1)
}

impl Nav {
    /// 目前這一站是第幾個；不見了的話就近找一個：同一份清單的下一列、上一列，都沒有才照順序。
    fn position(&self, stops: &[(i32, i32)]) -> Option<usize> {
        let At::Stop(i, p) = self.at else { return None };
        let line = |s: &(i32, i32)| p >= part::LINE && s.0 == i && s.1 >= part::LINE;
        stops
            .iter()
            .position(|s| *s == (i, p))
            .or_else(|| stops.iter().position(|s| line(s) && s.1 > p))
            .or_else(|| stops.iter().rposition(line))
            .or_else(|| (!stops.is_empty()).then(|| self.order.min(stops.len() - 1)))
    }

    /// 停的那一站還在不在；不在了就換到就近的一站（沒有就到「確定」）。
    /// 換到的不是同一份清單的另一列時記下來：那是別種東西，下一次的確定不執行。
    fn relocate(&mut self, stops: &[(i32, i32)]) {
        let At::Stop(i, p) = self.at else { return };
        match self.position(stops) {
            Some(k) => self.go(stops, k),
            None => self.at = At::Ok,
        }
        let same_list = |j, q| i == j && p >= part::LINE && q >= part::LINE;
        match self.at {
            At::Stop(j, q) if (i, p) == (j, q) || same_list(j, q) => {}
            _ => self.landed = true,
        }
    }

    /// 頁換了（手指點了別的分類）：不再編輯舊的那一格，改過的留著；從分類清單接著走。
    fn sync_page(&mut self, page: i32) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.number = None;
        self.typing = false;
        self.card = None;
        self.landed = false;
        self.at = At::Pages;
        self.order = 0;
    }

    fn go(&mut self, stops: &[(i32, i32)], k: usize) {
        if let Some(s) = stops.get(k) {
            self.at = At::Stop(s.0, s.1);
            self.order = k;
        }
    }

    fn key(&mut self, h: &SettingsHost<'_>, key: Key, repeat: bool) -> i32 {
        let mut rows = h.get_rows();
        if self.typing {
            match key {
                Key::Back => {
                    self.typing = false;
                    h.invoke_edit_undo();
                    return out::TAKEN;
                }
                Key::Ok if repeat => return out::TYPING,
                Key::Ok => {
                    self.typing = false;
                    return out::TAKEN;
                }
                Key::Up | Key::Down => {
                    self.typing = false;
                    // 演唱者的名字還沒加入：打到一半的留著
                    if !matches!(self.at, At::Stop(_, part::ADD)) {
                        h.invoke_edit_done();
                        // 照存下的值重建了：停得到的地方可能變了（清空色碼，「↺」就不見）
                        rows = h.get_rows();
                    }
                }
                Key::Left | Key::Right => return out::PASS,
            }
        }
        if self.card.is_some() {
            return self.card_key(h, key, repeat);
        }
        if let Some(n) = self.number {
            return self.number_key(h, &rows, n, key, repeat);
        }
        let st = stops(&rows, h.get_confirm());
        self.relocate(&st);
        let pos = self.position(&st);
        // 按住不放的連發不算：放開再按才算看到框了
        let landed = self.landed;
        self.landed = landed && repeat;
        if landed && key == Key::Ok {
            return out::TAKEN;
        }
        match (self.at, key) {
            (_, Key::Back) => return out::PASS,
            (_, Key::Ok) if repeat => {}
            (At::Pages, Key::Right | Key::Ok) => {
                let want = self.back_to.filter(|b| b.0 == h.get_page());
                let k = want
                    .and_then(|b| st.iter().position(|s| *s == (b.1, b.2)))
                    .unwrap_or(0);
                if st.is_empty() {
                    self.at = At::Ok;
                } else {
                    self.go(&st, k);
                }
            }
            (At::Pages, _) => return out::PAGES,
            (At::Stop(i, p), Key::Left) => {
                self.back_to = Some((h.get_page(), i, p));
                self.at = At::Pages;
                return out::PAGES;
            }
            (At::Stop(..), Key::Right) => {}
            (At::Stop(..), Key::Up) => self.go(&st, pos.unwrap_or(0).saturating_sub(1)),
            (At::Stop(..), Key::Down) => match pos {
                Some(k) if k + 1 < st.len() => self.go(&st, k + 1),
                _ => self.at = At::Ok,
            },
            (At::Stop(i, p), Key::Ok) => return self.act(h, &rows, i, p),
            (At::Ok | At::Cancel, Key::Up) if !st.is_empty() => self.go(&st, st.len() - 1),
            (At::Ok | At::Cancel, Key::Up | Key::Down) => {}
            (At::Ok, Key::Left) => self.at = At::Cancel,
            (At::Cancel, Key::Right) => self.at = At::Ok,
            (At::Cancel, Key::Left) => {
                self.at = At::Pages;
                return out::PAGES;
            }
            (At::Ok, Key::Right) => {}
            (At::Ok, Key::Ok) => h.invoke_ok(),
            (At::Cancel, Key::Ok) => h.invoke_cancel(),
        }
        out::TAKEN
    }

    /// 在一站上按確定。
    fn act(&mut self, h: &SettingsHost<'_>, rows: &ModelRc<SRow>, idx: i32, sub: i32) -> i32 {
        let Some(f) = field(rows, idx) else {
            return out::TAKEN;
        };
        match sub {
            part::RESET => {
                h.invoke_reset_field(idx);
                self.at = At::Stop(idx, part::MAIN);
            }
            part::YES => {
                h.set_confirm(-1);
                h.invoke_clear_records(idx);
                self.at = At::Stop(idx, part::MAIN);
            }
            part::NO => {
                h.set_confirm(-1);
                self.at = At::Stop(idx, part::MAIN);
            }
            part::COLOR => return self.type_in(h),
            part::ADD if f.kind == 19 => {
                return self.type_in(h);
            }
            part::ADD => h.invoke_folder_add(idx),
            part::MAIN => match f.kind {
                0 | 14 => {
                    let items: Vec<SharedString> = f.options.iter().collect();
                    let pick = Pick::Choice {
                        idx,
                        role: f.kind == 14,
                    };
                    let cur = usize::try_from(f.index).unwrap_or(0);
                    self.open(h, f.label, items, Vec::new(), cur, pick);
                }
                1 | 12 => h.invoke_bool_changed(idx, !f.checked),
                2 => {
                    h.invoke_edit_begin(idx, -1);
                    self.number = Some(Number {
                        idx,
                        cur: f.value,
                        held: 0,
                        moved: false,
                    });
                }
                7 | 10 => return self.type_in(h),
                9 => {
                    // 停在「取消」上：連按兩下確定不會清掉
                    h.set_confirm(idx);
                    self.at = At::Stop(idx, part::NO);
                }
                13 => h.invoke_skin_import(idx),
                _ => h.invoke_toggle_open(idx),
            },
            _ if f.kind == 19 => {
                let line = sub - part::LINE;
                let k = usize::try_from(line).unwrap_or(0);
                let name = f.singers.row_data(k).map(|s| s.name).unwrap_or_default();
                let items = vec![
                    f.options.row_data(1).unwrap_or_default(),
                    h.get_text().remove,
                ];
                self.open(h, name, items, Vec::new(), 0, Pick::Singer { idx, line });
            }
            _ => self.line_menu(h, &f, sub - part::LINE),
        }
        out::TAKEN
    }

    fn type_in(&mut self, h: &SettingsHost<'_>) -> i32 {
        if let At::Stop(idx, sub) = self.at {
            // 清單裡的一列（演唱者的顏色）：第幾列
            h.invoke_edit_begin(idx, (sub - part::LINE).max(-1));
        }
        self.typing = true;
        out::TYPING
    }

    /// 清單的一列：右鍵選單那幾項，停用的不列。
    fn line_menu(&mut self, h: &SettingsHost<'_>, f: &SField, line: i32) {
        let m = h.invoke_row_menu(f.idx, line);
        let all: Vec<crate::SMenu> = [m.a, m.b, m.c]
            .iter()
            .flat_map(|g| g.iter().collect::<Vec<_>>())
            .filter(|x| x.enabled && x.id != "hotkey.record")
            .collect();
        if all.is_empty() {
            return;
        }
        let k = usize::try_from(line).unwrap_or(0);
        let title = f
            .folders
            .row_data(k)
            .map(|d| d.path)
            .or_else(|| f.table.row_data(k).map(|r| r.a))
            .unwrap_or_default();
        let checks = all
            .iter()
            .map(|x| {
                if x.checkable {
                    1 + i32::from(x.checked)
                } else {
                    0
                }
            })
            .collect();
        let items = all.iter().map(|x| plain(&x.title)).collect();
        let ids = all.into_iter().map(|x| x.id).collect();
        self.open(
            h,
            title,
            items,
            checks,
            0,
            Pick::Command {
                idx: f.idx,
                line,
                ids,
            },
        );
    }

    fn open(
        &mut self,
        h: &SettingsHost<'_>,
        title: SharedString,
        items: Vec<SharedString>,
        checks: Vec<i32>,
        cur: usize,
        pick: Pick,
    ) {
        let count = items.len();
        h.set_dp_card_title(title.trim_end_matches(['：', ':']).into());
        h.set_dp_card(ModelRc::new(VecModel::from(items)));
        h.set_dp_card_checks(ModelRc::new(VecModel::from(checks)));
        self.card = Some(Card {
            pick,
            count,
            cur: cur.min(count.saturating_sub(1)),
        });
    }

    fn card_key(&mut self, h: &SettingsHost<'_>, key: Key, repeat: bool) -> i32 {
        let Some(c) = &mut self.card else {
            return out::TAKEN;
        };
        match key {
            Key::Up => c.cur = c.cur.saturating_sub(1),
            Key::Down => c.cur = (c.cur + 1).min(c.count.saturating_sub(1)),
            Key::Back | Key::Left => self.card = None,
            Key::Ok if !repeat => {
                let cur = c.cur;
                return self.picked(h, cur);
            }
            Key::Ok | Key::Right => {}
        }
        out::TAKEN
    }

    /// 選單卡選了第幾項（遙控器的確定、手指點都走這裡）。
    fn picked(&mut self, h: &SettingsHost<'_>, k: usize) -> i32 {
        let Some(c) = self.card.take() else {
            return out::TAKEN;
        };
        let at = i32::try_from(k).unwrap_or(0);
        match c.pick {
            Pick::Choice { role: true, .. } => h.invoke_role_changed(at),
            Pick::Choice { idx, role: false } => h.invoke_enum_changed(idx, at),
            Pick::Singer { idx, line } if k == 0 => {
                self.at = At::Stop(idx, part::LINE + line);
                return self.type_in(h);
            }
            Pick::Singer { idx, line } => h.invoke_singer_remove(idx, line),
            Pick::Font { idx, replace } => {
                let name = h.get_dp_card().row_data(k).unwrap_or_default();
                match replace {
                    Some(line) => h.invoke_font_changed(idx, line, name),
                    None => h.invoke_font_added(idx, name),
                }
            }
            Pick::Command { idx, line, ids } => {
                let Some(id) = ids.get(k) else {
                    return out::TAKEN;
                };
                if id == "font.add" || id == "font.change" {
                    h.invoke_font_filter(SharedString::new());
                    let names = h.get_font_choices().iter().map(|x| x.text).collect();
                    let title = h.get_dp_card().row_data(k).unwrap_or_default();
                    let replace = (id == "font.change").then_some(line);
                    self.open(h, title, names, Vec::new(), 0, Pick::Font { idx, replace });
                    return out::TAKEN;
                }
                h.invoke_row_command(idx, line, id.clone());
                // 上移、下移：框跟著那一列走
                let to = match id.as_str().rsplit_once('.').map(|x| x.1) {
                    Some("up") => line - 1,
                    Some("down") => line + 1,
                    _ => line,
                };
                self.at = At::Stop(idx, part::LINE + to);
            }
        }
        out::TAKEN
    }

    fn number_key(
        &mut self,
        h: &SettingsHost<'_>,
        rows: &ModelRc<SRow>,
        mut n: Number,
        key: Key,
        repeat: bool,
    ) -> i32 {
        let sign = match key {
            Key::Up | Key::Right => 1,
            Key::Down | Key::Left => -1,
            Key::Ok if repeat => return out::TAKEN,
            Key::Ok => {
                self.number = None;
                return out::TAKEN;
            }
            Key::Back => {
                self.number = None;
                // 看動過沒有、不比值：加了又減回來，草稿裡已經有這一格了
                if n.moved {
                    h.invoke_edit_undo();
                }
                return out::TAKEN;
            }
        };
        let Some(f) = field(rows, n.idx) else {
            self.number = None;
            return out::TAKEN;
        };
        n.held = if repeat { n.held + 1 } else { 0 };
        let v = (n.cur + sign * stride(n.held)).clamp(f.minimum, f.maximum);
        if v != n.cur {
            n.cur = v;
            n.moved = true;
            h.invoke_int_changed(n.idx, v);
        }
        self.number = Some(n);
        out::TAKEN
    }

    /// 動作做完，列可能換了（移除、改回樣式包、重建）：停的那一站不在了就換成最近的，框和下一次的確定才是同一個。
    fn settle(&mut self, h: &SettingsHost<'_>) {
        if !matches!(self.at, At::Stop(..)) || self.typing || self.number.is_some() {
            return;
        }
        self.relocate(&stops(&h.get_rows(), h.get_confirm()));
    }

    /// 畫面照現在的位置畫。
    fn show(&mut self, h: &SettingsHost<'_>) {
        if std::mem::take(&mut self.jumped) {
            h.set_dp_jump(h.get_dp_jump().wrapping_add(1));
        }
        let (idx, sub) = match self.at {
            At::Pages => (AT_PAGES, 0),
            At::Ok => (AT_OK, 0),
            At::Cancel => (AT_CANCEL, 0),
            At::Stop(i, p) => (i, p),
        };
        h.set_dp_first(self.order == 0);
        h.set_dp_sub(sub);
        h.set_dp_idx(idx);
        h.set_dp_edit(self.number.is_some());
        h.set_dp_typing(self.typing);
        h.set_dp_card_open(self.card.is_some());
        if let Some(c) = &self.card {
            h.set_dp_card_cur(i32::try_from(c.cur).unwrap_or(0));
        }
    }
}

/// 設定頁打開時：從分類清單開始。
pub fn reset(ui: &LyricsView) {
    NAV.with(|n| *n.borrow_mut() = Nav::default());
    Nav::default().show(&ui.global::<SettingsHost>());
}

/// 設定頁收到一個鍵。回 [`out`] 的其中一個。
pub fn key(ui: &LyricsView, text: &str, repeat: bool) -> i32 {
    let Some(k) = parse(text) else {
        return out::PASS;
    };
    let r = with_nav(ui, |n, h| n.key(h, k, repeat));
    // 這一下打開了別的視窗（字型管理庫…）：焦點是它的，不搶
    if r == out::TAKEN && crate::window_stack::stacked() {
        return out::TYPING;
    }
    r
}

/// 文字框裡按了確定：收下。這個鍵文字框還要看，所以等它看完，焦點才放回頁面。
fn typed(ui: &LyricsView) {
    with_nav(ui, |n, _| {
        n.typing = false;
        out::TAKEN
    });
    let w = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        if let Some(u) = w.upgrade() {
            with_nav(&u, |_, h| {
                h.invoke_edit_done();
                out::TAKEN
            });
        }
    });
    let h = ui.global::<SettingsHost>();
    h.set_refocus(h.get_refocus().wrapping_add(1));
}

/// 手指點了選單卡的第幾項；`-1`＝點旁邊、收掉。
pub fn card_picked(ui: &LyricsView, k: i32) {
    with_nav(ui, |n, h| match usize::try_from(k) {
        Ok(k) => n.picked(h, k),
        Err(_) => {
            n.card = None;
            out::TAKEN
        }
    });
}

/// 狀態拿出來用、用完放回：處理途中的回呼會改欄位、關設定頁，不可以一直借著。
fn with_nav(ui: &LyricsView, f: impl FnOnce(&mut Nav, &SettingsHost<'_>) -> i32) -> i32 {
    let h = ui.global::<SettingsHost>();
    let mut n = NAV.with(std::cell::RefCell::take);
    n.sync_page(h.get_page());
    let place = |n: &Nav| (n.at, stops(&h.get_rows(), h.get_confirm()).len());
    let before = place(&n);
    let r = f(&mut n, &h);
    n.settle(&h);
    // 框換了位置，或列多了少了（框還在同一站、位置卻移了）：畫面跟過去
    n.jumped = place(&n) != before;
    n.show(&h);
    if r == out::TYPING {
        // 位置先交給畫面，再叫那一格的文字框拿焦點
        h.set_dp_text_seq(h.get_dp_text_seq() + 1);
    }
    NAV.with(|x| *x.borrow_mut() = n);
    r
}

/// 主畫面接好時：上面的視窗（編輯器、字型管理庫、校正…）關掉、換回主畫面之後，焦點還給設定頁或播放器。
/// Slint 換內容時會把焦點清掉，不還的話遙控器與鍵盤都沒有作用。
pub fn keep_focus_after_windows(ui: &LyricsView) {
    let w = ui.as_weak();
    crate::window_stack::on_base_return(move || {
        let Some(u) = w.upgrade() else { return };
        let h = u.global::<SettingsHost>();
        if h.get_shown() {
            h.set_refocus(h.get_refocus().wrapping_add(1));
        } else {
            let g = u.global::<crate::Player>();
            g.set_refocus(g.get_refocus().wrapping_add(1));
        }
    });
}

/// 接上設定頁的回呼（主畫面建好時）。
pub fn connect(ui: &LyricsView) {
    let h = ui.global::<SettingsHost>();
    let w = ui.as_weak();
    h.on_dp_key(move |t, rep| w.upgrade().map_or(out::PASS, |u| key(&u, &t, rep)));
    let w = ui.as_weak();
    h.on_dp_reset(move || {
        if let Some(u) = w.upgrade() {
            reset(&u);
        }
    });
    h.on_covered(crate::window_stack::stacked);
    let w = ui.as_weak();
    h.on_dp_paged(move || {
        if let Some(u) = w.upgrade() {
            with_nav(&u, |_, _| out::TAKEN);
        }
    });
    let w = ui.as_weak();
    h.on_dp_typed(move || {
        if let Some(u) = w.upgrade() {
            typed(&u);
        }
    });
    let w = ui.as_weak();
    h.on_dp_card_picked(move |k| {
        if let Some(u) = w.upgrade() {
            card_picked(&u, k);
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use slint::platform::Key as K;
    use std::{cell::RefCell, rc::Rc};

    fn f(idx: i32, kind: i32) -> SField {
        SField {
            idx,
            kind,
            enabled: true,
            maximum: 100,
            ..SField::default()
        }
    }

    fn list(v: &[&str]) -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
        ))
    }

    fn folders(n: usize) -> ModelRc<crate::SFolder> {
        ModelRc::new(VecModel::from(vec![crate::SFolder::default(); n]))
    }

    /// 說明、勾選、停用的下拉、下拉、（數字、改過的下拉）、兩列的順序
    fn page() -> Vec<Vec<SField>> {
        let options = list(&["甲", "乙", "丙"]);
        vec![
            vec![f(0, 3)],
            vec![f(1, 1)],
            vec![SField {
                enabled: false,
                options: options.clone(),
                ..f(2, 0)
            }],
            vec![SField {
                options: options.clone(),
                index: 1,
                ..f(3, 0)
            }],
            vec![
                SField {
                    value: 95,
                    ..f(4, 2)
                },
                SField {
                    options,
                    state: "已覆寫".into(),
                    resettable: true,
                    ..f(5, 0)
                },
            ],
            vec![SField {
                folders: folders(2),
                ..f(6, 6)
            }],
        ]
    }

    type Log = Rc<RefCell<Vec<String>>>;

    /// 打開設定頁、放上 [`page`]；改動記在清單裡，數字照改（和真的一樣馬上套用）。
    fn open() -> (LyricsView, Log) {
        i_slint_backend_testing::init_no_event_loop();
        let ui = LyricsView::new().unwrap();
        let h = ui.global::<SettingsHost>();
        let rows: Vec<SRow> = page()
            .into_iter()
            .map(|r| SRow {
                items: ModelRc::new(VecModel::from(r)),
            })
            .collect();
        h.set_rows(ModelRc::new(VecModel::from(rows)));
        let log = Log::default();
        let l = log.clone();
        h.on_bool_changed(move |i, v| l.borrow_mut().push(format!("bool {i} {v}")));
        let l = log.clone();
        h.on_enum_changed(move |i, v| l.borrow_mut().push(format!("enum {i} {v}")));
        let l = log.clone();
        h.on_reset_field(move |i| l.borrow_mut().push(format!("reset {i}")));
        let l = log.clone();
        h.on_ok(move || l.borrow_mut().push("ok".into()));
        let l = log.clone();
        h.on_cancel(move || l.borrow_mut().push("cancel".into()));
        let l = log.clone();
        h.on_row_command(move |i, k, id| l.borrow_mut().push(format!("cmd {i} {k} {id}")));
        h.on_row_menu(|_, _| {
            let m = |id: &str, title: &str, enabled: bool, checkable: bool| crate::SMenu {
                id: id.into(),
                title: title.into(),
                enabled,
                checkable,
                checked: true,
            };
            let model = |v: Vec<crate::SMenu>| ModelRc::new(VecModel::from(v));
            crate::SMenus {
                a: model(vec![
                    m("order.up", "上移(&U)", false, false),
                    m("order.down", "下移(&D)", true, false),
                ]),
                b: model(vec![m("order.on", "啟用(&E)", true, true)]),
                c: model(Vec::new()),
            }
        });
        let l = log.clone();
        h.on_edit_begin(move |_, _| l.borrow_mut().push("begin".into()));
        let l = log.clone();
        h.on_edit_undo(move || l.borrow_mut().push("undo".into()));
        let l = log.clone();
        h.on_edit_done(move || l.borrow_mut().push("done".into()));
        let (l, w) = (log.clone(), ui.as_weak());
        h.on_int_changed(move |i, v| {
            l.borrow_mut().push(format!("int {i} {v}"));
            let rows = w.unwrap().global::<SettingsHost>().get_rows();
            let items = rows.row_data(4).unwrap().items;
            let mut f = items.row_data(0).unwrap();
            f.value = v;
            items.set_row_data(0, f);
        });
        reset(&ui);
        (ui, log)
    }

    /// 依序按；回最後一個鍵的結果。
    fn press(ui: &LyricsView, keys: &[K]) -> i32 {
        let mut r = out::PASS;
        for k in keys {
            r = key(ui, &SharedString::from(*k), false);
        }
        r
    }

    fn at(ui: &LyricsView) -> (i32, i32) {
        let h = ui.global::<SettingsHost>();
        (h.get_dp_idx(), h.get_dp_sub())
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut log.borrow_mut())
    }

    #[test]
    fn down_visits_every_stop_and_ends_at_ok() {
        let (ui, log) = open();
        assert_eq!(at(&ui), (AT_PAGES, 0));
        // 分類清單自己收上、下
        assert_eq!(press(&ui, &[K::DownArrow]), out::PAGES);
        assert_eq!(press(&ui, &[K::RightArrow]), out::TAKEN);
        let mut seen = vec![at(&ui)];
        for _ in 0..8 {
            press(&ui, &[K::DownArrow]);
            seen.push(at(&ui));
        }
        assert_eq!(
            seen,
            [
                (1, 0),
                (3, 0),
                (4, 0),
                (5, 0),
                (5, part::RESET),
                (6, part::LINE),
                (6, part::LINE + 1),
                (AT_OK, 0),
                (AT_OK, 0),
            ],
            "停用的與只有文字的不停；到底停在確定"
        );
        press(&ui, &[K::LeftArrow]);
        assert_eq!(at(&ui), (AT_CANCEL, 0));
        press(&ui, &[K::Return]);
        press(&ui, &[K::RightArrow, K::Return]);
        assert_eq!(take(&log), ["cancel", "ok"]);
        press(&ui, &[K::UpArrow]);
        assert_eq!(at(&ui), (6, part::LINE + 1));
    }

    #[test]
    fn left_goes_to_the_categories_and_right_returns_to_the_same_stop() {
        let (ui, _) = open();
        press(&ui, &[K::RightArrow, K::DownArrow]);
        assert_eq!(press(&ui, &[K::LeftArrow]), out::PAGES);
        assert_eq!(at(&ui), (AT_PAGES, 0));
        press(&ui, &[K::RightArrow]);
        assert_eq!(at(&ui), (3, 0));
        // 換了頁就從第一站開始
        press(&ui, &[K::LeftArrow]);
        ui.global::<SettingsHost>().set_page(1);
        press(&ui, &[K::RightArrow]);
        assert_eq!(at(&ui), (1, 0));
    }

    #[test]
    fn a_choice_opens_a_card_and_back_leaves_it_unchanged() {
        let (ui, log) = open();
        let h = ui.global::<SettingsHost>();
        press(&ui, &[K::RightArrow, K::Return]);
        assert_eq!(take(&log), ["bool 1 true"]);
        press(&ui, &[K::DownArrow, K::Return]);
        assert!(h.get_dp_card_open());
        assert_eq!((h.get_dp_card().row_count(), h.get_dp_card_cur()), (3, 1));
        press(&ui, &[K::DownArrow, K::DownArrow]);
        assert_eq!(h.get_dp_card_cur(), 2, "到底停住");
        assert_eq!(press(&ui, &[K::Back]), out::TAKEN);
        assert!(!h.get_dp_card_open() && take(&log).is_empty());
        press(&ui, &[K::Return, K::UpArrow, K::Return]);
        assert_eq!(take(&log), ["enum 3 0"]);
        assert!(!h.get_dp_card_open());
        // 沒有東西開著時，返回交給設定頁（＝取消）
        assert_eq!(press(&ui, &[K::Back]), out::PASS);
    }

    #[test]
    fn a_number_is_edited_in_place_and_back_restores_it() {
        let (ui, log) = open();
        let h = ui.global::<SettingsHost>();
        press(&ui, &[K::RightArrow, K::DownArrow, K::DownArrow, K::Return]);
        assert!(h.get_dp_edit());
        press(&ui, &[K::RightArrow, K::UpArrow, K::LeftArrow]);
        assert_eq!(take(&log), ["begin", "int 4 96", "int 4 97", "int 4 96"]);
        press(&ui, &[K::Back]);
        assert_eq!(take(&log), ["undo"]);
        assert!(!h.get_dp_edit());
        assert_eq!(at(&ui), (4, 0));
        // 加了又減回來：值相同，草稿裡已經有這一格了，照樣要放回去
        h.invoke_int_changed(4, 95);
        take(&log);
        press(&ui, &[K::Return, K::DownArrow, K::UpArrow, K::Back]);
        assert_eq!(take(&log), ["begin", "int 4 94", "int 4 95", "undo"]);
        // 沒有動過就什麼都不做
        press(&ui, &[K::Return, K::Back]);
        assert_eq!(take(&log), ["begin"]);
        // 按住：越來越快、不超過上限
        press(&ui, &[K::Return, K::LeftArrow]);
        for _ in 0..12 {
            key(&ui, &SharedString::from(K::LeftArrow), true);
        }
        assert_eq!(take(&log).last().unwrap(), "int 4 66");
        for _ in 0..12 {
            key(&ui, &SharedString::from(K::RightArrow), true);
        }
        assert_eq!(take(&log).last().unwrap(), "int 4 100");
        press(&ui, &[K::Return]);
        assert!(!h.get_dp_edit() && take(&log).is_empty());
    }

    fn put_rows(ui: &LyricsView, rows: Vec<Vec<SField>>) {
        let rows: Vec<SRow> = rows
            .into_iter()
            .map(|r| SRow {
                items: ModelRc::new(VecModel::from(r)),
            })
            .collect();
        ui.global::<SettingsHost>()
            .set_rows(ModelRc::new(VecModel::from(rows)));
    }

    /// 文字框：確定＝收下（之後的返回不再還原、再按確定重新開始打）；返回＝放回去；上下＝離開。
    #[test]
    fn return_accepts_the_text_and_back_restores_it() {
        let (ui, log) = open();
        put_rows(&ui, vec![vec![f(1, 7)], vec![f(2, 1)]]);
        assert_eq!(press(&ui, &[K::RightArrow, K::Return]), out::TYPING);
        let h = ui.global::<SettingsHost>();
        assert!(h.get_dp_typing());
        assert_eq!(press(&ui, &[K::LeftArrow]), out::PASS, "在字裡移動");
        typed(&ui);
        assert!(!h.get_dp_typing());
        assert_eq!(press(&ui, &[K::Back]), out::PASS, "不還原，照平常的返回");
        assert_eq!(take(&log), ["begin"]);
        assert_eq!(press(&ui, &[K::Return, K::Back]), out::TAKEN);
        assert_eq!(take(&log), ["begin", "undo"]);
        press(&ui, &[K::Return, K::DownArrow]);
        assert!(!h.get_dp_typing());
        assert_eq!(take(&log), ["begin", "done"]);
        assert_eq!(at(&ui), (2, 0));
    }

    /// 字型清單刪到空：還停得到「系統預設」那一列，叫得出新增、重設。
    #[test]
    fn an_empty_font_list_still_has_a_stop() {
        let (ui, log) = open();
        let fonts = |n| SField {
            open: true,
            folders: folders(n),
            ..f(1, 11)
        };
        put_rows(&ui, vec![vec![fonts(1)]]);
        press(&ui, &[K::RightArrow, K::DownArrow]);
        assert_eq!(at(&ui), (1, part::LINE));
        put_rows(&ui, vec![vec![fonts(0)]]);
        press(&ui, &[K::UpArrow, K::DownArrow]);
        assert_eq!(at(&ui), (1, part::EMPTY));
        press(&ui, &[K::Return, K::Return]);
        assert_eq!(take(&log), ["cmd 1 -1 order.down"]);
    }

    /// 動作把那一站拿掉了：框馬上換到最近的一站，下一次的確定作用在框住的那一個。
    #[test]
    fn the_ring_moves_at_once_when_its_stop_disappears() {
        let (ui, log) = open();
        let page = |n| {
            vec![
                vec![f(1, 1)],
                vec![SField {
                    folders: folders(n),
                    ..f(6, 6)
                }],
            ]
        };
        put_rows(&ui, page(1));
        let w = ui.as_weak();
        let gone = page(0);
        ui.global::<SettingsHost>().on_row_command(move |_, _, _| {
            put_rows(&w.unwrap(), gone.clone());
        });
        press(&ui, &[K::RightArrow, K::DownArrow]);
        assert_eq!(at(&ui), (6, part::LINE));
        press(&ui, &[K::Return, K::Return]);
        assert_eq!(at(&ui), (1, 0));
        // 換到了別種東西上：這一下只認框，再按才執行；按住的連發也不算
        for _ in 0..3 {
            key(&ui, &SharedString::from(K::Return), true);
        }
        press(&ui, &[K::Return]);
        assert!(take(&log).is_empty());
        press(&ui, &[K::Return]);
        assert_eq!(take(&log), ["bool 1 true"]);
    }

    /// 同一份清單還有別列：框移到隔壁那一列，連著移除不必多按。
    #[test]
    fn removing_a_line_keeps_the_ring_in_the_same_list() {
        let near = |p, st: &[(i32, i32)]| {
            let mut n = Nav {
                at: At::Stop(7, p),
                order: 1,
                ..Nav::default()
            };
            n.relocate(st);
            (n.at, n.landed)
        };
        let (l, all) = (part::LINE, (9, part::MAIN));
        let rest = [(7, l), (7, l + 4), all];
        assert_eq!(near(l + 2, &rest), (At::Stop(7, l + 4), false));
        assert_eq!(near(l + 5, &rest), (At::Stop(7, l + 4), false));
        // 最後一列也沒了：落到「全部改回」或「新增」，下一次的確定不執行
        assert_eq!(near(l, &[all]), (At::Stop(9, part::MAIN), true));
        assert_eq!(near(l, &[(7, part::ADD)]), (At::Stop(7, part::ADD), true));
        assert_eq!(near(l, &[]), (At::Ok, true));
    }

    /// 畫面跟著框捲：清單多了一列（框還在「新增」上、往下移了）、框跟著那一列下移，都要捲；沒有動的不捲。
    #[test]
    fn the_page_follows_the_ring_after_a_rebuild() {
        let (ui, _) = open();
        let page = |n| {
            vec![vec![SField {
                folders: folders(n),
                ..f(6, 5)
            }]]
        };
        put_rows(&ui, page(1));
        let h = ui.global::<SettingsHost>();
        let w = ui.as_weak();
        let more = page(2);
        h.on_folder_add(move |_| put_rows(&w.unwrap(), more.clone()));
        press(&ui, &[K::RightArrow, K::DownArrow]);
        assert_eq!(at(&ui), (6, part::ADD));
        let n = h.get_dp_jump();
        press(&ui, &[K::Return]);
        assert_eq!((at(&ui), h.get_dp_jump()), ((6, part::ADD), n + 1));
        // 清單的一列往下移：框跟著走
        press(&ui, &[K::UpArrow, K::UpArrow]);
        assert_eq!(at(&ui), (6, part::LINE));
        press(&ui, &[K::Return]);
        let n = h.get_dp_jump();
        press(&ui, &[K::Return]);
        assert_eq!((at(&ui), h.get_dp_jump()), ((6, part::LINE + 1), n + 1));
        // 沒有動的：手指可能捲到別的地方了，不拉回來
        let n = h.get_dp_jump();
        press(&ui, &[K::RightArrow]);
        assert_eq!(h.get_dp_jump(), n);
    }

    /// 編輯中用手指換到別的分類：不再改新的那一頁同號碼的欄位。
    #[test]
    fn changing_the_page_by_touch_ends_the_edit() {
        let (ui, log) = open();
        let h = ui.global::<SettingsHost>();
        press(&ui, &[K::RightArrow, K::DownArrow, K::DownArrow, K::Return]);
        assert!(h.get_dp_edit());
        take(&log);
        h.set_page(1);
        press(&ui, &[K::UpArrow]);
        assert!(!h.get_dp_edit() && take(&log).is_empty());
        assert_eq!(at(&ui), (AT_PAGES, 0));
    }

    #[test]
    fn reset_and_list_commands() {
        let (ui, log) = open();
        let h = ui.global::<SettingsHost>();
        press(&ui, &[K::RightArrow]);
        press(&ui, &[K::DownArrow; 4]);
        assert_eq!(at(&ui), (5, part::RESET));
        press(&ui, &[K::Return]);
        assert_eq!(take(&log), ["reset 5"]);
        press(&ui, &[K::DownArrow, K::DownArrow, K::Return]);
        let items: Vec<SharedString> = h.get_dp_card().iter().collect();
        assert_eq!(items, ["下移", "啟用"], "停用的不列、助記符拿掉");
        assert_eq!(h.get_dp_card_checks().iter().collect::<Vec<_>>(), [0, 2]);
        press(&ui, &[K::Return]);
        assert_eq!(take(&log), ["cmd 6 0 order.down"]);
        assert_eq!(at(&ui), (6, part::LINE + 1), "框跟著那一列");
    }
}
