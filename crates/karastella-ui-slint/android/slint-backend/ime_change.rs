//! 輸入法送來的是整段文字，只換有變的那一段（Karastella 的修改；上游沒有）。
//!
//! Android 每次都把整段文字、游標與組字的範圍交過來，上游照著把文字框的內容整段刪掉再寫回去。文字框的復原記的就是
//! 這兩步：在一行中間用輸入法打一個字，按一次「復原」整行變空。這裡先和文字框現有的內容比對：
//!
//! - 只換有變的那一段；沒有變（組字中、只移動游標）就不換，不留下復原的紀錄；
//! - 輸入法拿既有的字重新組字時（在英文單字後面按刪除鍵、點進單字），直接改那個字，不先從文字裡拿掉；
//! - 選起來再打字時，輸入法一開始組字就刪掉選取的字，確定時才插入。確定的時候先把選取的字放回來、再一次換掉，
//!   復原時兩步才認得出是一對（和電腦上一樣）；
//! - 只刪不加時，刪完照樣通知 App（`edited`）。上游在輸入法刪掉最後一個字時不通知；
//! - 還沒確定的組字，在離開文字框以前先照一般的「確定」寫進去（[`ImeChange::leaving`]）。上游直接插進文字、不記進復原，
//!   之後按「復原」時記的位置和文字對不上，會停在一個字的中間而當掉。

use i_slint_core::SharedString;
use i_slint_core::api::Window;
use i_slint_core::input::{InternalKeyEvent, KeyEvent, KeyEventType};
use i_slint_core::item_tree::{ItemRc, ItemWeak};
use i_slint_core::items::TextInput;
use i_slint_core::window::WindowInner;
use std::cell::{Cell, RefCell};
use std::ops::Range;

/// 輸入法那一邊現在的樣子。位置都是 `text` 裡的位元組；沒有在組字時 `compose` 是空的範圍
pub(crate) struct Update<'a> {
    pub(crate) text: &'a str,
    pub(crate) cursor: usize,
    pub(crate) anchor: usize,
    pub(crate) compose: Range<usize>,
}

#[derive(Default)]
pub(crate) struct ImeChange {
    /// 正在拿既有的字重新組字：組的字直接就是文字，到組完為止
    reshaping: Cell<bool>,
    /// 有還沒確定的組字的文字框
    composing: RefCell<ItemWeak>,
    /// 開始組字時刪掉了選取的字，之後文字還沒有別的變化：哪一個文字框、刪掉之後的文字
    replaced: RefCell<Option<(ItemWeak, SharedString)>>,
}

fn focused(window: &Window) -> Option<ItemRc> {
    WindowInner::from_pub(window)
        .focus_item
        .borrow()
        .upgrade()
        .filter(|item| item.downcast::<TextInput>().is_some())
}

/// 前面有幾個位元組相同（停在字的邊界），最多 `limit`
fn same_start(a: &str, b: &str, limit: usize) -> usize {
    let mut n = a
        .bytes()
        .zip(b.bytes())
        .take(limit)
        .take_while(|(a, b)| a == b)
        .count();
    while !(a.is_char_boundary(n) && b.is_char_boundary(n)) {
        n -= 1;
    }
    n
}

/// 後面有幾個位元組相同（停在字的邊界），最多 `limit`
fn same_end(a: &str, b: &str, limit: usize) -> usize {
    let mut n = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take(limit)
        .take_while(|(a, b)| a == b)
        .count();
    while !(a.is_char_boundary(a.len() - n) && b.is_char_boundary(b.len() - n)) {
        n -= 1;
    }
    n
}

/// `old` 變成 `new`：換掉 `old` 的哪一段、換成什麼。`cursor`：改完之後 `new` 裡的游標——同一個字連打好幾次時，
/// 新的那一個算在游標前面，復原才會和前面打的併成一步
fn changed<'a>(old: &str, new: &'a str, cursor: usize) -> (Range<usize>, &'a str) {
    let shorter = old.len().min(new.len());
    let tail = same_end(old, new, shorter.min(new.len() - cursor));
    let head = same_start(old, new, shorter - tail);
    let tail = same_end(old, new, shorter - head);
    (head..old.len() - tail, &new[head..new.len() - tail])
}

impl ImeChange {
    /// 要送給文字框的事件
    pub(crate) fn event(&self, window: &Window, update: Update<'_>) -> InternalKeyEvent {
        let Update {
            text,
            cursor,
            anchor,
            compose,
        } = update;
        let item = focused(window);
        let input = item.as_ref().and_then(|i| i.downcast::<TextInput>());
        let now = || {
            input
                .as_ref()
                .map(|i| i.as_pin_ref().text())
                .unwrap_or_default()
        };
        let mut old = now();
        let idle = input
            .as_ref()
            .is_none_or(|i| i.as_pin_ref().preedit_text().is_empty());

        if compose.is_empty() {
            self.reshaping.set(false);
        } else if idle && !self.reshaping.get() {
            // 開始組字。組字的範圍原本就有字、又不是先選取起來的：拿既有的字重新組字
            let (head, tail) = (&text[..compose.start], &text[compose.end..]);
            let had =
                old.len() > head.len() + tail.len() && old.starts_with(head) && old.ends_with(tail);
            let selected = input
                .as_ref()
                .map(|i| i.as_pin_ref().selection_anchor_and_cursor())
                .is_some_and(|s| s == (head.len(), old.len().saturating_sub(tail.len())));
            self.reshaping.set(had && !selected);
        }
        let compose = if self.reshaping.get() {
            cursor..cursor
        } else {
            compose
        };
        let composing = !compose.is_empty();
        if !composing && let Some(item) = &item {
            self.put_back(window, item);
            old = now();
        }
        *self.composing.borrow_mut() = item
            .as_ref()
            .filter(|_| composing)
            .map(ItemRc::downgrade)
            .unwrap_or_default();

        // 組字不算在文字裡
        let outside = |at: usize| {
            if at <= compose.start {
                at
            } else if at >= compose.end {
                at - compose.len()
            } else {
                compose.start
            }
        };
        let (cursor, anchor) = (outside(cursor), outside(anchor));
        let new = [&text[..compose.start], &text[compose.end..]].concat();

        let (mut replace, mut with) = changed(&old, &new, cursor.max(anchor));
        if composing && idle {
            let selected = input
                .as_ref()
                .map(|i| i.as_pin_ref().selection_anchor_and_cursor());
            // 一樣的字連在一起時，算出來的那一段可能差幾個字：看刪掉的長度就好
            let removed = with.is_empty()
                && !replace.is_empty()
                && selected.is_some_and(|(a, c)| c - a == replace.len());
            *self.replaced.borrow_mut() = item
                .as_ref()
                .filter(|_| removed)
                .map(|i| (i.downgrade(), new.as_str().into()));
        }
        let only_removes = with.is_empty() && !replace.is_empty();
        // 只刪不加、游標就停在刪掉的地方：不另外指定游標，文字框刪完會自己放好並通知 App
        let place = !(only_removes && cursor == replace.start && anchor == replace.start);
        if only_removes && place {
            // 游標在別的地方：連旁邊的一個字一起換，才會通知 App
            let (start, tail) = (replace.start, old.len() - replace.end);
            if let Some(c) = new[..start].chars().next_back() {
                replace.start -= c.len_utf8();
                with = &new[replace.start..start];
            } else if let Some(c) = new[start..].chars().next() {
                replace.end += c.len_utf8();
                with = &new[start..new.len() - tail + c.len_utf8()];
            }
        }

        let at = input
            .as_ref()
            .map_or(0, |i| i.as_pin_ref().cursor_position(&old)) as i32;
        let mut key_event = KeyEvent::default();
        key_event.text = SharedString::from(with);
        InternalKeyEvent {
            event_type: if composing {
                KeyEventType::UpdateComposition
            } else {
                KeyEventType::CommitComposition
            },
            preedit_text: text[compose.clone()].into(),
            preedit_selection: composing.then_some(0..compose.len() as i32),
            replacement_range: (!replace.is_empty() || !with.is_empty())
                .then_some(replace.start as i32 - at..replace.end as i32 - at),
            cursor_position: place.then_some(cursor as i32),
            anchor_position: place.then_some(anchor as i32),
            key_event,
            ..Default::default()
        }
    }

    /// 開始組字時刪掉的選取：文字從那時起沒有變過的話放回來，接下來換掉它就是一步
    fn put_back(&self, window: &Window, item: &ItemRc) {
        let Some((on, after)) = self.replaced.take() else {
            return;
        };
        if on.upgrade().as_ref() != Some(item) {
            return;
        }
        if let Some(input) = item.downcast::<TextInput>()
            && input.as_pin_ref().text() == after
        {
            let adapter = WindowInner::from_pub(window).window_adapter();
            input.as_pin_ref().undo(&adapter, item);
        }
    }

    /// 文字框要失去焦點了（`InputMethodRequest::Disable`，Slint 把組字插進文字以前），或手指按下了：還沒確定的組字先照
    /// 一般的「確定」寫進去。回 true＝真的有；焦點還在的話，要請輸入法放掉組字
    pub(crate) fn leaving(&self, window: &Window) -> bool {
        self.reshaping.set(false);
        let Some(item) = self.composing.take().upgrade() else {
            return false;
        };
        let Some(input) = item.downcast::<TextInput>() else {
            return false;
        };
        let preedit = input.as_pin_ref().preedit_text();
        if preedit.is_empty() {
            return false;
        }
        // 放回來之後選取的還是那幾個字，確定的字會換掉它
        self.put_back(window, &item);
        let mut key_event = KeyEvent::default();
        key_event.text = preedit;
        let event = InternalKeyEvent {
            event_type: KeyEventType::CommitComposition,
            key_event,
            ..Default::default()
        };
        let adapter = WindowInner::from_pub(window).window_adapter();
        item.borrow().as_ref().key_event(&event, &adapter, &item);
        true
    }
}
