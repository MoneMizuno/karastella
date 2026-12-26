//! 文字框的復原與重做。Slint 1.19 的 `TextInput` 自己記的那一份有兩個地方要把關（每個平台都一樣）：
//!
//! - 選取之後打字、貼上、輸入法確定，它記成「刪掉選取」「插入」兩步：按一次復原只退回一半，整格先變空，看起來像字不見了。
//!   這裡一次走完那一對。
//! - 復原之後又改了字，它沒有把重做清掉：再按重做會插到舊的位置，落在一個字的中間時整個程式會當掉。這裡記著還有幾步能重做，
//!   改過字之後一步也不給。
//!
//! 所以文字框的復原與重做一律經過這裡：按鍵在視窗最外層先攔下來（[`key`]），我們自己的文字框的右鍵選單叫 [`step`]，標準文字框
//! 的右鍵選單在它拿到焦點時換成我們的（[`own_menu`]、[`pick`]；ui/kit.slint 的 `KTextMenu`，樣子一樣）。直接叫 Slint 的
//! `undo()`、`redo()` 的話，這裡記的步數就對不上。

use i_slint_core::item_tree::ParentItemTraversalMode;
use i_slint_core::items::{AccessibleRole, ContextMenu, InputType};
use slint::LogicalPosition;
use slint::platform::WindowAdapter;
use slint::private_unstable_api::re_exports::{
    ItemRc, ItemTreeWeak, ItemWeak, TextInput, VRc, WindowInner,
};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::pin::Pin;
use std::rc::Rc;

type Adapter = Rc<dyn WindowAdapter>;
type Input<'a> = Pin<&'a TextInput>;

/// 一份字的長度與雜湊：只拿來比是不是同一份，不必留著整首歌詞。
type Mark = (usize, u64);

fn mark(text: &str) -> Mark {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    (text.len(), h.finish())
}

/// 復原過的一個文字框。
struct Kept {
    item: ItemWeak,
    /// 最近一次復原、重做之後的字；和現在的不同＝又改過了
    text: Mark,
    /// 還能重做的：每一次復原 Slint 走了幾步，最近的在最後面
    undone: Vec<usize>,
}

/// 右鍵選單開在哪裡（視窗座標）、哪幾項能選。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ask {
    pub x: f32,
    pub y: f32,
    /// 有選取：剪下、複製
    pub selected: bool,
    /// 有字：全選
    pub filled: bool,
    /// 不能改：復原、重做、剪下、貼上都不行
    pub locked: bool,
}

/// 打開我們自己的右鍵選單（每個視窗接自己的）。
pub type Open = Rc<dyn Fn(Ask)>;

thread_local! {
    static KEPT: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
    /// 看過的文字框（標準的，右鍵選單已經換過）
    static SEEN: RefCell<Vec<ItemWeak>> = const { RefCell::new(Vec::new()) };
    /// 右鍵選單是在哪個文字框上打開的
    static ON: RefCell<Option<ItemWeak>> = const { RefCell::new(None) };
}

/// 這個鍵（Ctrl 按著時的字、有沒有 Shift）是復原（假）還是重做（真）。重做兩種都認，和 Qt 版的文字框一樣（Slint 每個平台只認
/// 一種）；macOS 只有 ⇧⌘Z。
fn which(text: &str, shift: bool) -> Option<bool> {
    match (text.to_lowercase().as_str(), shift) {
        ("z", _) => Some(shift),
        ("y", false) if !cfg!(target_os = "macos") => Some(true),
        _ => None,
    }
}

/// 視窗最外層的按鍵：是復原或重做、焦點也在能改的文字框時在這裡做完，回真（不再往下送）。
pub fn key(win: &slint::Window, text: &str, shift: bool) -> bool {
    which(text, shift).is_some_and(|redo| step(win, redo))
}

/// 有焦點的文字框復原（`redo` 是假）或重做一次。焦點不在能改的文字框上時回假。
pub fn step(win: &slint::Window, redo: bool) -> bool {
    let inner = WindowInner::from_pub(win);
    let Some(item) = inner.focus_item.borrow().upgrade() else {
        return false;
    };
    step_on(&item, &inner.window_adapter(), redo)
}

fn step_on(item: &ItemRc, adapter: &Adapter, redo: bool) -> bool {
    let Some(input) = item.downcast::<TextInput>() else {
        return false;
    };
    let input = input.as_pin_ref();
    if !input.enabled() || input.read_only() {
        return false;
    }
    // 正在組字：位置是照還沒確定的字算的，先不動
    if !input.preedit_text().is_empty() {
        return true;
    }
    let before = input.text();
    let mut undone = take(item, &before);
    if redo {
        if let Some(steps) = undone.pop() {
            let mut last = before.len();
            for _ in 0..steps {
                last = input.text().len();
                input.redo(adapter, item);
            }
            // 游標放在剛補回來的字後面、剛刪掉的地方。Slint 把游標與選取放回最後那一步之前的：插入的從前面那一頭算，刪除的
            // 從後面那一頭算，差多少就移多少（不能拿字來比：旁邊有一樣的字時分不出是哪一個）
            let more = signed(input.text().len()) - signed(last);
            let (anchor, cursor) = selection(input);
            let from = if more > 0 {
                anchor.min(cursor)
            } else {
                anchor.max(cursor)
            };
            input.set_selection_offsets(adapter, item, from + more, from + more);
        }
    } else {
        undone.extend(back(input, adapter, item));
    }
    if !undone.is_empty() {
        KEPT.with(|k| {
            k.borrow_mut().push(Kept {
                item: item.downgrade(),
                text: mark(&input.text()),
                undone,
            });
        });
    }
    true
}

/// 拿出這個文字框還能重做的；復原之後字又改過的，全部作廢。已經不在的文字框順便拿掉。
fn take(item: &ItemRc, text: &str) -> Vec<usize> {
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        k.retain(|x| x.item.upgrade().is_some());
        k.iter()
            .position(|x| x.item.upgrade().as_ref() == Some(item))
            .map(|i| k.swap_remove(i))
            .filter(|x| x.text == mark(text))
            .map(|x| x.undone)
            .unwrap_or_default()
    })
}

/// 復原一次，停在一半的接著走完；整對換成同樣的字、看不出變化的也接著走。回走了幾步，沒有可以復原的時 `None`。
fn back(input: Input, adapter: &Adapter, item: &ItemRc) -> Option<usize> {
    let start = input.text();
    let at = selection(input);
    let mut steps = 0;
    loop {
        let before = input.text();
        input.undo(adapter, item);
        let now = input.text();
        if now == before {
            break;
        }
        steps += 1;
        // 剛才那一步是「插入」、插入之前有選取：選取還沒有補回來。Slint 把游標與選取放回那一步之前的，沒有選取時兩個一樣
        let (anchor, cursor) = selection(input);
        if (now.len() >= before.len() || anchor == cursor) && now != start {
            return Some(steps);
        }
    }
    if steps == 0 || input.text() != start {
        return (steps > 0).then_some(steps);
    }
    // 走到底都看不出變化：放回去，當作沒有可以復原的
    for _ in 0..steps {
        input.redo(adapter, item);
    }
    input.set_selection_offsets(adapter, item, at.0, at.1);
    None
}

fn selection(input: Input) -> (i32, i32) {
    (
        input.anchor_position_byte_offset(),
        input.cursor_position_byte_offset(),
    )
}

fn signed(len: usize) -> i32 {
    i32::try_from(len).unwrap_or(i32::MAX)
}

/// 焦點在這個畫面（`tree`；Android 好幾層畫面共用一個視窗）的標準文字框（`LineEdit`、`TextEdit`）上：把它的右鍵選單換成我們的，
/// 右鍵、長按、選單鍵都是同一個入口。每按一個鍵、每一格叫一次；看過的不再看。
pub fn own_menu(win: &slint::Window, tree: &ItemTreeWeak, open: &Open) {
    let Some(item) = WindowInner::from_pub(win).focus_item.borrow().upgrade() else {
        return;
    };
    let fresh = SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if s.iter().any(|w| w.upgrade().as_ref() == Some(&item)) {
            return false;
        }
        s.retain(|w| w.upgrade().is_some());
        // 按鈕之類的不記：焦點常常換，記了沒有用
        let text = item.downcast::<TextInput>().is_some() && belongs(&item, tree);
        if text {
            s.push(item.downgrade());
        }
        text
    });
    // 標準的：裡面的輸入框自己不報輔助角色（外面那一層報）；我們自己的文字框不是這樣，右鍵選單也已經是自己的
    if !fresh || item.accessible_role() != AccessibleRole::None {
        return;
    }
    let mut up = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(around) = up {
        let Some(menu) = around.downcast::<ContextMenu>() else {
            up = around.parent_item(ParentItemTraversalMode::StopAtPopups);
            continue;
        };
        let (on, at, open) = (item.downgrade(), around.downgrade(), open.clone());
        ContextMenu::FIELD_OFFSETS
            .show()
            .apply_pin(menu.as_pin_ref())
            .set_handler(move |(p,): &(LogicalPosition,)| asked(&on, &at, *p, &open));
        return;
    }
}

fn belongs(item: &ItemRc, tree: &ItemTreeWeak) -> bool {
    let mut top = item.clone();
    while let Some(up) = top.parent_item(ParentItemTraversalMode::FindAllParents) {
        top = up;
    }
    tree.upgrade()
        .is_some_and(|t| VRc::ptr_eq(&t, top.item_tree()))
}

/// 標準文字框要打開右鍵選單：開我們的。`p` 從 `menu` 的左上角算起。
fn asked(on: &ItemWeak, menu: &ItemWeak, p: LogicalPosition, open: &Open) {
    let (Some(item), Some(menu)) = (on.upgrade(), menu.upgrade()) else {
        return;
    };
    let Some(input) = item.downcast::<TextInput>() else {
        return;
    };
    let input = input.as_pin_ref();
    let corner = menu.map_to_window(menu.geometry().origin);
    ON.with(|o| *o.borrow_mut() = Some(on.clone()));
    open(Ask {
        x: corner.x + p.x,
        y: corner.y + p.y,
        selected: input.has_selection() && input.input_type() != InputType::Password,
        filled: !input.text().is_empty(),
        locked: input.read_only() || !input.enabled(),
    });
}

/// 我們的右鍵選單選了哪一項：0 復原、1 重做、2 剪下、3 複製、4 貼上、5 全選。
pub fn pick(win: &slint::Window, kind: i32) {
    let Some(item) = ON.with(|o| o.borrow().as_ref().and_then(ItemWeak::upgrade)) else {
        return;
    };
    let Some(input) = item.downcast::<TextInput>() else {
        return;
    };
    let input = input.as_pin_ref();
    let adapter = WindowInner::from_pub(win).window_adapter();
    match kind {
        0 | 1 => {
            step_on(&item, &adapter, kind == 1);
        }
        2 => input.cut(&adapter, &item),
        3 => input.copy(&adapter),
        4 => input.paste(&adapter, &item),
        _ => input.select_all(&adapter, &item),
    }
}
