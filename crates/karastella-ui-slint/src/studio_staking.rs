//! Studio Rust 版的打樁模式（tag.stakeMode，Ctrl+Shift+T；
//! Qt 版 `apps/karastella_studio/staking.py`）。
//!
//! - 另一個獨立的模式，有自己的游標：（軌, 行, 列〔原文／讀音〕, 第幾個單位, 在第幾個字之前）。歌詞表在那個字前面畫一條直線
//!   （主視窗照 [`CursorView::prefix`] 量寬度畫）。
//! - 按鍵（只在歌詞表有焦點時；主視窗的按鍵處理先交給 [`Staking::key`]）：← → 移一個字（跨單位）、↑ ↓ 換行、Tab 換原文／讀音、
//!   打點鍵（F／J）或 Enter 在游標前面打樁（已經有就拿掉）、Esc 離開；Ctrl+T 或 1～4 回到打點模式（游標接在同一個字）。
//!   Space 照常播放／暫停（邊聽邊打；不攔）。
//! - 原文：在單位的中間打樁＝分割單位；在單位的開頭（和前一個單位的交界）＝和前一個單位合併（都走主視窗的切分流程：會丟時間時先預覽）。
//! - 讀音：核心 `toggle_reading_stake`——還沒分段的讀音記成樁（只存在專案檔；打點照樁切）；已經分段的讀音在段中間＝切開、
//!   在交界＝合併。
//! - 打點模式（Ctrl+T）和打樁模式一鍵來回：進一個就離開另一個，游標留在同一行。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{RowView, Session, StakeEffect, StakeRefusal};
use karastella_core::ir::Id;

fn tk(src: &str) -> String {
    crate::tc("Staking", "", src)
}

/// 游標在原文還是讀音那一列。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Text,
    Reading,
}

/// 打樁游標。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub track: Id,
    pub line: Id,
    pub row: Row,
    pub unit: usize,
    /// 在第幾個字之前（字＝Unicode 純量值）
    pub ch: usize,
}

/// 歌詞表要畫的游標：（第幾列, 第幾個單位, 讀音那一列？, 游標前面那段字）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorView {
    pub table_row: usize,
    pub unit: usize,
    pub reading: bool,
    /// 那一格裡游標前面的字（主視窗量它的寬度，在後面畫直線）
    pub prefix: String,
}

/// 原文要做的切分（交給主視窗的切分流程；先選到那個單位）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seg {
    /// 和前一個單位合併
    MergePrev,
    /// 在這個單位文字裡的位元組位置切開
    Split(usize),
}

/// 一行的單位：（原文, 讀音）。
fn units_of(s: &Session, track: Id, line: Id) -> Vec<(String, Option<String>)> {
    s.row_of(track, line)
        .and_then(|r| s.row_view(r))
        .map(|v| v.units.into_iter().map(|u| (u.text, u.reading)).collect())
        .unwrap_or_default()
}

fn text_of(units: &[(String, Option<String>)], row: Row, unit: usize) -> String {
    match row {
        Row::Text => units[unit].0.clone(),
        Row::Reading => units[unit].1.clone().unwrap_or_default(),
    }
}

fn has_reading(units: &[(String, Option<String>)], k: usize) -> bool {
    units
        .get(k)
        .is_some_and(|u| u.1.as_ref().is_some_and(|r| !r.is_empty()))
}

/// 游標放到合法的位置（單位、字夾在範圍裡；讀音列但那個單位沒有讀音時換回原文）。
#[must_use]
pub fn place(units: &[(String, Option<String>)], mut c: Cursor) -> Cursor {
    if units.is_empty() {
        return Cursor {
            row: Row::Text,
            unit: 0,
            ch: 0,
            ..c
        };
    }
    c.unit = c.unit.min(units.len() - 1);
    if c.row == Row::Reading && !has_reading(units, c.unit) {
        c.row = Row::Text;
    }
    let n = text_of(units, c.row, c.unit).chars().count();
    c.ch = c.ch.min(n.saturating_sub(1));
    c
}

/// ← →：移一個字（跨單位；讀音列只走有讀音的單位；到頭停住）。
#[must_use]
pub fn moved(units: &[(String, Option<String>)], c: Cursor, step: i64) -> Cursor {
    if units.is_empty() {
        return c;
    }
    let (row, mut unit) = (c.row, c.unit);
    let mut ch = i64::try_from(c.ch).unwrap_or(0) + step;
    loop {
        let n = i64::try_from(text_of(units, row, unit).chars().count()).unwrap_or(0);
        if (0..n).contains(&ch) {
            break;
        }
        let forward = ch >= n;
        let mut nxt = i64::try_from(unit).unwrap_or(0) + if forward { 1 } else { -1 };
        while row == Row::Reading
            && (0..units.len() as i64).contains(&nxt)
            && !has_reading(units, nxt as usize)
        {
            nxt += if forward { 1 } else { -1 };
        }
        if !(0..units.len() as i64).contains(&nxt) {
            ch = ch.clamp(0, (n - 1).max(0));
            break;
        }
        unit = nxt as usize;
        if forward {
            ch = 0;
        } else {
            ch = i64::try_from(text_of(units, row, unit).chars().count()).unwrap_or(1) - 1;
        }
    }
    place(
        units,
        Cursor {
            unit,
            ch: usize::try_from(ch.max(0)).unwrap_or(0),
            ..c
        },
    )
}

/// 主視窗交給打樁模式的東西。
pub struct Host {
    pub with_session: crate::studio_tidy::WithSession,
    /// 原文的切分：先選到（軌, 行, 單位），再走主視窗的切分流程（會丟時間時先預覽）
    #[allow(clippy::type_complexity)]
    pub seg: Rc<dyn Fn(Id, Id, usize, Seg)>,
    /// 核心改了文件（讀音的樁）：重畫歌詞表、時間軸、標題列的未存記號
    pub changed: Rc<dyn Fn()>,
    pub status: Rc<dyn Fn(&str)>,
    /// 歌詞表的打樁游標（None＝不畫）；捲到那一列
    pub show_cursor: Rc<dyn Fn(Option<CursorView>)>,
    /// 選單 tag.stakeMode 的勾
    pub check: Rc<dyn Fn(bool)>,
    /// 打點模式開著嗎、離開打點模式
    pub tap_active: Rc<dyn Fn() -> bool>,
    pub exit_tap: Rc<dyn Fn()>,
    /// 進打點模式並換成這個對象（line／word／reading／kana）、游標停在這一站；進不去（例：沒有音訊）回 false
    #[allow(clippy::type_complexity)]
    pub enter_tap: Rc<dyn Fn(&str, Id, Id, Station) -> bool>,
    /// 目前的打點對象（Ctrl+T 回去用）
    pub tap_target: Rc<dyn Fn() -> String>,
}

/// 打樁模式（主視窗一個）。
pub struct Staking {
    host: Host,
    active: Cell<bool>,
    cursor: RefCell<Option<Cursor>>,
}

/// 指令 ID。
pub const ACTION: &str = "tag.stakeMode";

impl Staking {
    #[must_use]
    pub fn new(host: Host) -> Rc<Staking> {
        Rc::new(Staking {
            host,
            active: Cell::new(false),
            cursor: RefCell::default(),
        })
    }

    #[must_use]
    pub fn active(&self) -> bool {
        self.active.get()
    }

    #[must_use]
    pub fn cursor(&self) -> Option<Cursor> {
        *self.cursor.borrow()
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 讀文件（借用期間不能再借）。
    fn read<T: Default>(&self, f: impl FnOnce(&Session) -> T) -> T {
        let mut out = None;
        let mut f = Some(f);
        (self.host.with_session)(&mut |s: &mut Session| {
            if let Some(f) = f.take() {
                out = Some(f(s));
            }
        });
        out.unwrap_or_default()
    }

    pub fn toggle(&self) {
        if self.active.get() {
            self.exit();
        } else {
            self.enter();
        }
    }

    /// 進打樁模式：游標從目前的選取（打點游標）來（換模式不跳位置）。
    pub fn enter(&self) {
        let start = self.read(|s| {
            if s.row_count() == 0 {
                return None;
            }
            let sel = s.selection();
            let (track, line, station) = match sel.line {
                Some((t, l)) => (t, l, sel.station),
                None => {
                    let v: RowView = s.row_view(0)?;
                    (v.track, v.line, Station::Head)
                }
            };
            Some((track, line, station, from_station(s, track, line, station)))
        });
        let Some((track, line, _station, (row, unit, ch))) = start else {
            (self.host.check)(false);
            self.say(&tk("沒有歌詞可以打樁。"));
            return;
        };
        if (self.host.tap_active)() {
            // 一鍵來回：離開打點模式，游標留在同一行
            (self.host.exit_tap)();
        }
        self.active.set(true);
        (self.host.check)(true);
        self.put(Cursor {
            track,
            line,
            row,
            unit,
            ch,
        });
        self.hint();
    }

    /// 照假名編輯 ▸ 先打樁再蓋（Qt 版 kana_edit.stake_first）：進打樁模式、游標換到讀音那一列。
    /// 讀音顯示切成雙行、時間軸的讀音列打開、狀態列的說明由主視窗做（和邊打樁邊蓋共用）。進不去時回 false。
    pub fn stake_first(&self) -> bool {
        if !self.active.get() {
            self.enter();
        }
        if !self.active.get() {
            return false;
        }
        if self.cursor().is_some_and(|c| c.row == Row::Text) {
            self.toggle_row();
        }
        true
    }

    pub fn exit(&self) {
        if !self.active.get() {
            return;
        }
        self.active.set(false);
        *self.cursor.borrow_mut() = None;
        (self.host.check)(false);
        (self.host.show_cursor)(None);
        self.say(&tk("離開打樁模式。"));
    }

    /// 文件換了（開檔、關檔）：離開。
    pub fn document_changed(&self) {
        self.exit();
    }

    fn put(&self, c: Cursor) {
        let view = self.read(|s| {
            let units = units_of(s, c.track, c.line);
            let c = place(&units, c);
            let r = s.row_of(c.track, c.line)?;
            let text = if units.is_empty() {
                String::new()
            } else {
                text_of(&units, c.row, c.unit)
            };
            Some((
                c,
                CursorView {
                    table_row: r,
                    unit: c.unit,
                    reading: c.row == Row::Reading,
                    prefix: text.chars().take(c.ch).collect(),
                },
            ))
        });
        match view {
            Some((c, v)) => {
                *self.cursor.borrow_mut() = Some(c);
                (self.host.show_cursor)(Some(v));
            }
            None => {
                *self.cursor.borrow_mut() = Some(c);
                (self.host.show_cursor)(None);
            }
        }
    }

    fn hint(&self) {
        self.say(&tk(
            "先打樁再蓋：← → 移動一個字、Tab 切換原文／讀音、F／J 或 Enter 在游標前打樁（再按一次即移除）、Esc 離開；Ctrl+T 或 1～4 返回打點（游標停在同一個字）。",
        ));
    }

    /// ← →
    pub fn move_by(&self, step: i64) {
        let Some(c) = self.cursor() else { return };
        let next = self.read(|s| Some(moved(&units_of(s, c.track, c.line), c, step)));
        if let Some(n) = next {
            self.put(n);
        }
    }

    /// ↑ ↓：換到上一行／下一行（跳過讀音列與沒有單位的行）。
    pub fn line_by(&self, step: i64) {
        let Some(c) = self.cursor() else { return };
        let next = self.read(|s| {
            let r = i64::try_from(s.row_of(c.track, c.line)?).ok()?;
            let mut k = r + step;
            while (0..i64::try_from(s.row_count()).unwrap_or(0)).contains(&k) {
                let v = s.row_view(usize::try_from(k).ok()?)?;
                if v.kind != karastella_core::edit::groups::RowKind::Reading && !v.units.is_empty()
                {
                    return Some(Cursor {
                        track: v.track,
                        line: v.line,
                        row: c.row,
                        unit: c.unit.min(v.units.len() - 1),
                        ch: 0,
                    });
                }
                k += step;
            }
            None
        });
        if let Some(n) = next {
            self.put(n);
        }
    }

    /// Tab：換原文／讀音（原文換到讀音時，這個單位沒有讀音就找最近一個有讀音的）。
    pub fn toggle_row(&self) {
        let Some(c) = self.cursor() else { return };
        if c.row == Row::Reading {
            self.put(Cursor {
                row: Row::Text,
                ch: 0,
                ..c
            });
            return;
        }
        let near = self.read(|s| {
            let units = units_of(s, c.track, c.line);
            let mut order: Vec<usize> = (0..units.len()).collect();
            order.sort_by_key(|&k| k.abs_diff(c.unit));
            order.into_iter().find(|&k| has_reading(&units, k))
        });
        match near {
            Some(k) => self.put(Cursor {
                row: Row::Reading,
                unit: k,
                ch: 0,
                ..c
            }),
            None => self.say(&tk("這一行沒有讀音。")),
        }
    }

    /// 在游標前面打樁（已經有就拿掉）。
    pub fn stake(&self) {
        let Some(c) = self.cursor() else { return };
        if c.row == Row::Reading {
            if c.ch == 0 {
                self.say(&tk("讀音的第一個字之前不需打樁。"));
                return;
            }
            let mut got = None;
            (self.host.with_session)(&mut |s: &mut Session| {
                got = Some(s.toggle_reading_stake(c.track, c.line, c.unit, 0, c.ch));
            });
            match got {
                Some(Ok((_cs, effect))) => {
                    (self.host.changed)();
                    self.put(c);
                    self.say(&effect_text(effect));
                }
                Some(Err(e)) => self.say(&crate::tf(
                    "Staking",
                    "此處無法打樁（{0}）。",
                    &[refusal_code(e)],
                )),
                None => {}
            }
            return;
        }
        // 原文
        let units = self.read(|s| units_of(s, c.track, c.line));
        if units.is_empty() {
            return;
        }
        if c.ch == 0 {
            if c.unit == 0 {
                self.say(&tk("行的開頭不需打樁。"));
                return;
            }
            let prev_len = units[c.unit - 1].0.chars().count();
            (self.host.seg)(c.track, c.line, c.unit, Seg::MergePrev);
            self.put(Cursor {
                unit: c.unit - 1,
                ch: prev_len,
                ..c
            });
            return;
        }
        let text = &units[c.unit].0;
        let cut: usize = text.chars().take(c.ch).map(char::len_utf8).sum();
        (self.host.seg)(c.track, c.line, c.unit, Seg::Split(cut));
        self.put(Cursor {
            unit: c.unit + 1,
            ch: 0,
            ..c
        });
    }

    /// 回到打點模式並換成 `target`（進不去時留在打樁）。打點游標落在打樁游標所在的單位。
    pub fn back_to_tap(&self, target: &str) {
        let Some(c) = self.cursor() else { return };
        let station = self
            .read(|s| Some(tap_station(s, c, target)))
            .unwrap_or(Station::Head);
        self.exit();
        if !(self.host.enter_tap)(target, c.track, c.line, station) {
            self.enter();
        }
    }

    /// 按鍵（歌詞表有焦點、打樁模式開著時，主視窗先交給這裡）：處理了回 true。`tap`＝這是打點鍵（照實體鍵位，主視窗判斷）。
    pub fn key(
        &self,
        text: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        repeat: bool,
        tap: bool,
    ) -> bool {
        use slint::platform::Key;
        if !self.active.get() {
            return false;
        }
        let k = |key: Key| -> bool {
            let c: char = key.into();
            text.starts_with(c) && text.chars().count() == 1
        };
        let plain = !ctrl && !shift && !alt;
        if ctrl && !shift && !alt && text.eq_ignore_ascii_case("t") {
            let t = (self.host.tap_target)();
            self.back_to_tap(&t);
            return true;
        }
        if plain {
            let target = match text {
                "1" => Some("line"),
                "2" => Some("word"),
                "3" => Some("reading"),
                "4" => Some("kana"),
                _ => None,
            };
            if let Some(t) = target {
                self.back_to_tap(t);
                return true;
            }
        }
        if tap || (plain && k(Key::Return)) {
            if !repeat {
                self.stake();
            }
            return true;
        }
        if !plain {
            return false;
        }
        if k(Key::LeftArrow) {
            self.move_by(-1);
        } else if k(Key::RightArrow) {
            self.move_by(1);
        } else if k(Key::UpArrow) {
            self.line_by(-1);
        } else if k(Key::DownArrow) {
            self.line_by(1);
        } else if k(Key::Tab) {
            self.toggle_row();
        } else if k(Key::Escape) {
            self.exit();
        } else {
            return false;
        }
        true
    }

    /// 測試用：`staking.dump`（游標）、`staking.key:<left|right|up|down|tab|enter|esc|ctrl+t|1..4>`、`staking.stake`。
    pub fn test_command(&self, cmd: &str) -> bool {
        use slint::platform::Key;
        if cmd == "staking.dump" {
            match self.cursor() {
                Some(c) => {
                    let (row, units) = self.read(|s| {
                        (
                            s.row_of(c.track, c.line)
                                .map_or(-1, |r| i64::try_from(r).unwrap_or(-1)),
                            units_of(s, c.track, c.line),
                        )
                    });
                    let text = if units.is_empty() {
                        String::new()
                    } else {
                        text_of(&units, c.row, c.unit)
                    };
                    println!(
                        "測試：打樁 列 {row}｜{}｜單位 {}｜字 {}｜「{}」▏「{}」",
                        if c.row == Row::Reading {
                            "讀音"
                        } else {
                            "原文"
                        },
                        c.unit,
                        c.ch,
                        text.chars().take(c.ch).collect::<String>(),
                        text.chars().skip(c.ch).collect::<String>()
                    );
                }
                None => println!("測試：打樁 關"),
            }
            return true;
        }
        if cmd == "staking.stake" {
            self.stake();
            return true;
        }
        let Some(k) = cmd.strip_prefix("staking.key:") else {
            return false;
        };
        let named = |key: Key| -> String { char::from(key).to_string() };
        let (text, ctrl) = match k {
            "left" => (named(Key::LeftArrow), false),
            "right" => (named(Key::RightArrow), false),
            "up" => (named(Key::UpArrow), false),
            "down" => (named(Key::DownArrow), false),
            "tab" => (named(Key::Tab), false),
            "enter" => (named(Key::Return), false),
            "esc" => (named(Key::Escape), false),
            "ctrl+t" => ("t".to_string(), true),
            x => (x.to_string(), false),
        };
        self.key(&text, ctrl, false, false, false, false);
        true
    }
}

/// 照全假名打點的站（核心 `Session::kana_stations`）：（所在單位, 文字, 時間, 一起寫的單位）。
type Stations = [(Option<usize>, String, Option<i64>, Option<usize>)];

/// 第 `k` 站在哪個單位、那個單位裡前面還有幾個字。
fn kana_place(st: &Stations, k: usize) -> Option<(usize, usize)> {
    let w = st.get(k)?.0?;
    let before = st[..k]
        .iter()
        .filter(|x| x.0 == Some(w))
        .map(|x| x.1.chars().count())
        .sum();
    Some((w, before))
}

/// 單位 `unit` 的第 `ch` 個字在第幾站。`plain`＝站的字和游標那一列的字是同一份（讀音那一列，或沒有讀音的原文）；
/// 不是的話（游標在有讀音的原文上）只能落在那個單位的第一站。
fn kana_station_at(st: &Stations, unit: usize, ch: usize, plain: bool) -> Option<usize> {
    let mut first = None;
    let mut before = 0;
    for (k, x) in st.iter().enumerate().filter(|(_, x)| x.0 == Some(unit)) {
        if first.is_none() {
            first = Some(k);
            if !plain {
                break;
            }
        }
        before += x.1.chars().count();
        if before > ch {
            return Some(k);
        }
    }
    first
}

/// 打點游標 → 打樁游標的（列, 單位, 字）：單位那一格的開頭；照全假名打點的站落在那個假名前面（換模式不跳位置）。
fn from_station(s: &Session, track: Id, line: Id, station: Station) -> (Row, usize, usize) {
    match station {
        Station::Unit(i) => (Row::Text, i, 0),
        Station::Kana(k) => {
            let place = s
                .kana_stations(track, line)
                .and_then(|(st, _)| kana_place(&st, k));
            let Some((unit, ch)) = place else {
                return (Row::Text, 0, 0);
            };
            let row = if has_reading(&units_of(s, track, line), unit) {
                Row::Reading
            } else {
                Row::Text
            };
            (row, unit, ch)
        }
        _ => (Row::Text, 0, 0),
    }
}

/// 打樁游標 → 打點游標要停的站：行頭；逐字、讀音行是那個單位；照全假名打點是游標那個字所在的那一站。
fn tap_station(s: &Session, c: Cursor, target: &str) -> Station {
    match target {
        "line" => Station::Head,
        "kana" => {
            let plain =
                c.row == Row::Reading || !has_reading(&units_of(s, c.track, c.line), c.unit);
            s.kana_stations(c.track, c.line)
                .and_then(|(st, _)| kana_station_at(&st, c.unit, c.ch, plain))
                .map_or(Station::Unit(c.unit), Station::Kana)
        }
        _ => Station::Unit(c.unit),
    }
}

fn effect_text(e: StakeEffect) -> String {
    match e {
        StakeEffect::Added => tk("讀音打了一根樁（只存在專案檔）。"),
        StakeEffect::Removed => tk("已移除此樁。"),
        StakeEffect::Split => tk("讀音的這一段切成兩段。"),
        StakeEffect::Merged { lost } if lost > 0 => {
            tk("已與前一段合併（已移除後一段的時間，可按 Ctrl+Z 復原）。")
        }
        StakeEffect::Merged { .. } => tk("已與前一段合併。"),
    }
}

fn refusal_code(e: StakeRefusal) -> &'static str {
    match e {
        StakeRefusal::ReadOnly => "read_only",
        StakeRefusal::NoReading => "no_reading",
        StakeRefusal::BadPlace => "bad_place",
    }
}

/// 打樁時的選取（主視窗的切分流程要先選到那個單位）。
#[must_use]
pub fn selection_for(track: Id, line: Id, unit: usize) -> Selection {
    Selection::at(track, line, Station::Unit(unit))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn units() -> Vec<(String, Option<String>)> {
        vec![
            ("日本".into(), Some("にほん".into())),
            ("の".into(), None),
            ("歌".into(), Some("うた".into())),
        ]
    }

    fn cur(row: Row, unit: usize, ch: usize) -> Cursor {
        Cursor {
            track: Id::new(1).unwrap(),
            line: Id::new(2).unwrap(),
            row,
            unit,
            ch,
        }
    }

    #[test]
    fn text_moves_across_units_and_stops_at_the_ends() {
        let u = units();
        let c = moved(&u, cur(Row::Text, 0, 1), 1);
        assert_eq!((c.unit, c.ch), (1, 0));
        let c = moved(&u, c, 1);
        assert_eq!((c.unit, c.ch), (2, 0));
        let c = moved(&u, c, 1);
        assert_eq!((c.unit, c.ch), (2, 0));
        let c = moved(&u, cur(Row::Text, 1, 0), -1);
        assert_eq!((c.unit, c.ch), (0, 1));
        let c = moved(&u, cur(Row::Text, 0, 0), -1);
        assert_eq!((c.unit, c.ch), (0, 0));
    }

    #[test]
    fn reading_row_skips_units_without_reading() {
        let u = units();
        let c = moved(&u, cur(Row::Reading, 0, 2), 1);
        assert_eq!((c.row, c.unit, c.ch), (Row::Reading, 2, 0));
        let c = moved(&u, c, -1);
        assert_eq!((c.unit, c.ch), (0, 2));
    }

    #[test]
    fn switching_modes_stays_on_the_same_kana() {
        // 日本（に｜ほん）の（の）歌（うた）
        let st = [
            (Some(0), "に"),
            (Some(0), "ほん"),
            (Some(1), "の"),
            (Some(2), "うた"),
        ]
        .map(|(w, t)| (w, t.to_string(), None, None))
        .to_vec();
        // 打點 → 打樁：落在那個假名前面
        assert_eq!(kana_place(&st, 0), Some((0, 0)));
        assert_eq!(kana_place(&st, 1), Some((0, 1)));
        assert_eq!(kana_place(&st, 3), Some((2, 0)));
        assert_eq!(kana_place(&st, 9), None);
        // 打樁 → 打點：游標那個字所在的那一站
        assert_eq!(kana_station_at(&st, 0, 0, true), Some(0));
        assert_eq!(kana_station_at(&st, 0, 1, true), Some(1));
        assert_eq!(kana_station_at(&st, 0, 2, true), Some(1));
        assert_eq!(kana_station_at(&st, 2, 1, true), Some(3));
        // 游標在有讀音的原文上：那個單位的第一站；超過最後一個字也是；沒有站的單位沒有
        assert_eq!(kana_station_at(&st, 0, 1, false), Some(0));
        assert_eq!(kana_station_at(&st, 1, 5, true), Some(2));
        assert_eq!(kana_station_at(&st, 7, 0, true), None);
    }

    #[test]
    fn place_clamps_and_falls_back_to_text() {
        let u = units();
        let c = place(&u, cur(Row::Reading, 1, 5));
        assert_eq!((c.row, c.unit, c.ch), (Row::Text, 1, 0));
        let c = place(&u, cur(Row::Text, 9, 9));
        assert_eq!((c.unit, c.ch), (2, 0));
        let c = place(&[], cur(Row::Reading, 3, 3));
        assert_eq!((c.row, c.unit, c.ch), (Row::Text, 0, 0));
    }
}
