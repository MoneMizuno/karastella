//! 每個視窗的文字框接到復原與重做的把關（undo_step.rs）、我們自己的右鍵選單（ui/kit.slint 的 `KTextMenu`）。

use crate::undo_step::{self, Open};
use slint::ComponentHandle;
use slint::private_unstable_api::re_exports::ItemTreeWeak;
use std::rc::Rc;

/// 不經過 window_stack 打開的視窗（播放器、桌面歌詞設定）自己接。
macro_rules! wire_window {
    ($c:expr) => {{
        use slint::ComponentHandle as _;
        use slint::private_unstable_api::re_exports::{ItemTreeVTable, VRc};
        let tree: VRc<ItemTreeVTable, _> = $c.clone_strong().into();
        $crate::text_menu::wire($c, VRc::downgrade(&VRc::into_dyn(tree)));
    }};
}
pub(crate) use wire_window;

/// 接上 `c`（`tree` 是它自己）。
pub fn wire<C>(c: &C, tree: ItemTreeWeak)
where
    C: ComponentHandle + 'static,
    for<'a> crate::KStack<'a>: slint::Global<'a, C>,
{
    let g = c.global::<crate::KStack>();
    g.on_layer_now(crate::window_stack::layer);
    let w = c.as_weak();
    g.on_undo_key(move |text, shift| {
        w.upgrade()
            .is_some_and(|c| undo_step::key(c.window(), &text, shift))
    });
    let w = c.as_weak();
    g.on_undo_step(move |redo| {
        if let Some(c) = w.upgrade() {
            undo_step::step(c.window(), redo);
        }
    });
    let w = c.as_weak();
    g.on_menu_picked(move |kind| {
        if let Some(c) = w.upgrade() {
            undo_step::pick(c.window(), kind);
        }
    });
    let w = c.as_weak();
    let open: Open = Rc::new(move |a| {
        if let Some(c) = w.upgrade() {
            let g = c.global::<crate::KStack>();
            g.set_menu_x(a.x);
            g.set_menu_y(a.y);
            g.set_menu_selected(a.selected);
            g.set_menu_filled(a.filled);
            g.set_menu_locked(a.locked);
            g.set_menu_seq(g.get_menu_seq().wrapping_add(1));
        }
    });
    let w = c.as_weak();
    g.on_text_focus(move || {
        if let Some(c) = w.upgrade() {
            undo_step::own_menu(c.window(), &tree, &open);
        }
    });
}
