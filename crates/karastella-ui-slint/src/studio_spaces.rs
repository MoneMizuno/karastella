//! 文字面板的空白可視化（檢視 ▸ 空白可視化；studio-ui §2.2；PV-450；Qt 版是文件選項的 ShowTabsAndSpaces）。
//!
//! Slint 的文字框沒有這個功能：問它每個空白畫在哪裡，在同一個位置疊一個記號（`ui/plainedit.slint` 的 `SpaceMark`，和歌詞表
//! 同一種樣子）。只算看得到的那幾行；文字、字型、字級、捲動、框的高、樣子有變才重算。

use std::cell::{Cell, RefCell};
use std::pin::Pin;
use std::rc::Rc;

use slint::private_unstable_api::re_exports::{
    ItemRc, ItemWeak, LogicalPoint, TextInput, WindowInner,
};
use slint::{ComponentHandle, Model, SharedString};

use crate::studio_table::SPACES;

/// 一次最多標這麼多個：再多就看不清楚了，也不讓超長的行拖慢打字。
const LIMIT: usize = 3000;
/// 找不到文字框時隔幾格再找（每一格約 33 毫秒）：要走一遍整個視窗的元件。
const RETRY: u32 = 3;

#[derive(Clone, PartialEq)]
struct Key {
    text: SharedString,
    font: SharedString,
    scale: f32,
    top: f32,
    height: f32,
    style: i32,
    /// 文字框自己的寬、高與視窗的縮放：還沒排好版時是 0，那時問不到位置
    size: (f32, f32),
    factor: f32,
}

pub struct Spaces {
    ui: slint::Weak<crate::StudioWindow>,
    /// 文字面板的文字框：Slint 沒有公開的做法問「這個字畫在哪裡」，經 `private_unstable_api`；升級 Slint 時要重看
    input: RefCell<ItemWeak>,
    wait: Cell<u32>,
    last: RefCell<Option<Key>>,
    marks: Rc<slint::VecModel<crate::TextSpace>>,
}

impl Spaces {
    #[must_use]
    pub fn new(ui: &crate::StudioWindow) -> Rc<Spaces> {
        let me = Rc::new(Spaces {
            ui: ui.as_weak(),
            input: RefCell::default(),
            wait: Cell::new(0),
            last: RefCell::default(),
            marks: Rc::new(slint::VecModel::default()),
        });
        ui.global::<crate::StudioTextTab>()
            .set_spaces(slint::ModelRc::from(me.marks.clone()));
        me
    }

    /// 每一格叫一次。`style`：記號的樣子（0＝關著）；面板沒開時不算。
    pub fn tick(&self, style: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<crate::StudioTextTab>();
        if g.get_ws_style() != style {
            g.set_ws_style(style);
        }
        let text = g.get_text();
        if style == 0 || !ui.get_tp_shown() || !text.contains(SPACES) {
            if self.marks.row_count() > 0 {
                self.marks.set_vec(Vec::new());
            }
            *self.last.borrow_mut() = None;
            return;
        }
        if self.wait.get() > 0 {
            self.wait.set(self.wait.get() - 1);
            return;
        }
        let Some(rc) = self.find(&ui, &text) else {
            self.wait.set(RETRY);
            return;
        };
        let size = rc.geometry().size;
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let key = Key {
            text,
            font: g.get_font(),
            scale: g.get_scale(),
            top: g.get_view_y(),
            height: g.get_view_h(),
            style,
            size: (size.width, size.height),
            factor: ui.window().scale_factor(),
        };
        if self.last.borrow().as_ref() == Some(&key) {
            return;
        }
        if let Some(v) = places(&ui, &rc, &key) {
            self.marks.set_vec(v);
            *self.last.borrow_mut() = Some(key);
        }
    }

    /// 標了幾個（測試用）。
    #[must_use]
    pub fn count(&self) -> usize {
        self.marks.row_count()
    }

    fn find(&self, ui: &crate::StudioWindow, text: &SharedString) -> Option<ItemRc> {
        let is_it = |t: Pin<&TextInput>| !t.single_line() && t.text().as_str() == text.as_str();
        let known = self.input.borrow().upgrade();
        if let Some(rc) = known
            && rc
                .downcast::<TextInput>()
                .is_some_and(|t| is_it(t.as_pin_ref()))
        {
            return Some(rc);
        }
        let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
        let found = search(&root, &is_it)?;
        *self.input.borrow_mut() = found.downgrade();
        Some(found)
    }
}

/// 看得到的那幾行裡每個空白在哪裡。視窗還沒出現時繪製端答不出位置（一律回第一個字、大小 0 的位置），回 None：之後再試。
fn places(ui: &crate::StudioWindow, rc: &ItemRc, key: &Key) -> Option<Vec<crate::TextSpace>> {
    let input = rc.downcast::<TextInput>()?;
    let adapter = WindowInner::from_pub(ui.window()).window_adapter();
    let text = key.text.as_str();
    let at = |x: f32, y: f32| {
        input
            .as_pin_ref()
            .byte_offset_for_position(LogicalPoint::new(x, y), &adapter, rc)
            .0
            .min(text.len())
    };
    let rect = |byte: usize| {
        adapter.renderer().text_input_cursor_rect_for_byte_offset(
            input.as_pin_ref(),
            rc,
            byte,
            Default::default(),
        )
    };
    if rect(0).size.height <= 0.0 {
        return None;
    }
    let from = line_start(text, at(0.0, (-key.top).max(0.0)));
    let to = line_end(text, at(1.0e6, key.height - key.top));
    Some(
        text.get(from..to)?
            .match_indices(SPACES)
            .take(LIMIT)
            .map(|(i, s)| {
                let (a, b) = (rect(from + i), rect(from + i + s.len()));
                crate::TextSpace {
                    x: f32::midpoint(a.origin.x, b.origin.x),
                    y: a.origin.y,
                    h: a.size.height,
                }
            })
            .collect(),
    )
}

/// 走一遍元件樹，找第一個符合的文字框。
fn search(item: &ItemRc, is_it: &dyn Fn(Pin<&TextInput>) -> bool) -> Option<ItemRc> {
    if item
        .downcast::<TextInput>()
        .is_some_and(|t| is_it(t.as_pin_ref()))
    {
        return Some(item.clone());
    }
    let mut next = item.first_child();
    while let Some(child) = next {
        if let Some(found) = search(&child, is_it) {
            return Some(found);
        }
        next = child.next_sibling();
    }
    None
}

/// `byte` 那一行的開頭。
fn line_start(text: &str, byte: usize) -> usize {
    text.get(..byte)
        .and_then(|t| t.rfind('\n'))
        .map_or(0, |i| i + 1)
}

/// `byte` 那一行的結尾（不含換行）。
fn line_end(text: &str, byte: usize) -> usize {
    text.get(byte..)
        .and_then(|t| t.find('\n'))
        .map_or(text.len(), |i| byte + i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_around_a_byte() {
        let t = "ab\nか き\nz";
        assert_eq!(line_start(t, 0), 0);
        assert_eq!(line_end(t, 1), 2);
        // 第二行（「か」三個位元組、空白、「き」）
        assert_eq!(line_start(t, 6), 3);
        assert_eq!(line_end(t, 6), 10);
        assert_eq!(line_start(t, 11), 11);
        assert_eq!(line_end(t, 11), t.len());
        // 不在字的邊界上（不會發生，但不能當掉）
        assert_eq!(line_start(t, 4), 0);
        assert_eq!(line_end(t, 4), t.len());
    }
}
