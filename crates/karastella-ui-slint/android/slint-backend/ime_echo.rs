//! 輸入法送來一次更新，只回報一次結果（Karastella 的修改；上游沒有）。
//!
//! 輸入法改了文字之後，i-slint-core 分兩步套用：先把整段文字換掉（游標暫時在最後面），再把游標放回輸入法說的位置，
//! 兩步各通知一次平台（`InputMethodRequest::Update`）。游標本來就在最後面時兩次一樣；在文字中間時，第一次的游標與
//! 組字位置都是錯的。Java 那一邊照著改，輸入法正在組的字就失去標記，輸入法以為沒有輸入進去又送一次：電視的 Gboard
//! 按一下會插入十幾個同樣的字。
//!
//! 套用的期間先把通知留著（[`ImeEcho::hold`]），套用完只送最後一次（[`ImeEcho::release`]）。App 在這期間改了文字
//! （例如只收數字的欄位）時，最後一次就是改過的結果，照樣送到。套用的期間焦點換到別的欄位、對話框關掉時，舊欄位的不送
//! （[`from_focused`]）：新的欄位拿到焦點時另外通知過了。

use i_slint_core::api::Window;
use i_slint_core::items::TextInput;
use i_slint_core::window::{InputMethodProperties, WindowInner};
use std::cell::{Cell, RefCell};

#[derive(Debug)]
pub(crate) struct ImeEcho<T> {
    held: Cell<bool>,
    last: RefCell<Option<T>>,
}

impl<T> Default for ImeEcho<T> {
    fn default() -> Self {
        Self {
            held: Cell::new(false),
            last: RefCell::new(None),
        }
    }
}

impl<T> ImeEcho<T> {
    /// 開始套用輸入法送來的更新
    pub(crate) fn hold(&self) {
        self.held.set(true);
        self.forget();
    }

    /// 要通知平台：現在就送時原樣交回；套用到一半時留著，蓋掉前一次
    pub(crate) fn offer(&self, update: T) -> Option<T> {
        if !self.held.get() {
            return Some(update);
        }
        *self.last.borrow_mut() = Some(update);
        None
    }

    /// 焦點換到別的欄位、或離開了：前面留著的是舊欄位的，不送
    pub(crate) fn forget(&self) {
        *self.last.borrow_mut() = None;
    }

    /// 套用完了：交回最後一次（沒有就不必送）
    pub(crate) fn release(&self) -> Option<T> {
        self.held.set(false);
        self.last.take()
    }
}

/// 留著的通知是不是現在拿著焦點的文字框送的。換上別的內容（關掉對話框）時，舊的文字框不知道自己失去焦點，還會送。
pub(crate) fn from_focused(window: &Window, update: &InputMethodProperties) -> bool {
    WindowInner::from_pub(window)
        .focus_item
        .borrow()
        .upgrade()
        .and_then(|item| item.downcast::<TextInput>())
        .is_some_and(|input| input.as_pin_ref().text() == update.text)
}
