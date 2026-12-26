//! Android 只有一個視窗：Studio 與它的對話框疊在這個視窗上（design/tablet-adaptation §9 A-3、PV-434）。
//!
//! Slint 的 Android 後端整個 App 只給一個視窗；元件第一次用到視窗時會把自己設成視窗的內容，之後的
//! `show`／`hide` 不會換回來。所以這裡記一疊：顯示＝換上去、關掉＝換回下面那一個；最底下是播放器。
//!
//! - 對話框（繼承 `KDialog` 的）疊上來時：底下那一層的畫面截圖變暗當底，對話框照 PC 的大小置中，
//!   上面加一條標題列（標題＋✕）。Studio 主視窗佔滿整個畫面。
//! - 關閉處理（PC 的視窗標題列 ✕）每一層各記各的：共用視窗的 `on_close_requested` 只會記最後設的那一個。
//!   ✕ 與返回鍵（[`close_top`]）照那一層的關閉處理。
//! - 關掉時不呼叫元件自己的 `hide`：共用視窗的 `hide` 會放掉「還有視窗開著」的計數，事件迴圈可能因此結束。
//! - 對話框在顯示之前不要碰它的 `window`：第一次碰就會被換上畫面。最底下那一層由 [`remember_base`]
//!   登記（播放器顯示時）；沒登記時才拿第一次疊的時候視窗上的內容。
//! - PC 每個元件各自是一個視窗，照系統對話框的慣例（design/dialogs §1；Qt 版的 `exec`）：會改專案資料的對話框開著時，
//!   先開的視窗都不能操作（按一下＝把對話框帶到前面）；開在主視窗中央；Windows 上掛在主視窗上（一直在它上面、一起縮到最小）。
//!   哪些不擋（主視窗、尋找、批次、多版本對齊、說明）寫在 `lib.rs` 的 `hosted!`。
//! - 測試可以用 [`single_window`] 在 PC 上模擬 Android（`tests/window_stack.rs`）。
//! - 返回鍵：按鍵事件送給視窗上現在那一層（疊上來的是 Studio 或對話框，不是播放器）。那一層沒接的話，
//!   Android 照預設關掉 App——所以 Java 的 `onBackPressed`／`finish` 先問 [`stacked`]，有疊就改成 [`close_top`]
//!   （`intent::register_back`）。

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use std::rc::Rc;

use i_slint_core::{item_tree::ParentItemTraversalMode, items::AccessibleRole};
use slint::ComponentHandle;
use slint::platform::WindowAdapter;
use slint::private_unstable_api::re_exports::{
    ItemRc, ItemTreeRc, ItemTreeWeak, Orientation, VRc, WindowInner, WindowKind,
};

/// 對話框疊上來的樣子：底圖（底下那一層的截圖）與照 PC 量好的大小（邏輯像素）。
pub struct Layer {
    pub backdrop: slint::Image,
    pub width: f32,
    pub height: f32,
}

/// 一個鍵按下時的修飾鍵與是不是按住的連發。`command`＝Ctrl、Alt、Meta 任一個。
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyMods {
    pub shift: bool,
    pub command: bool,
    pub repeat: bool,
}

/// 遙控器在對話框裡的按鍵：換欄位、文字框上的鍵、是不是停在下拉選單上、確定；走到畫面外時往上移多少、
/// 走到看不出焦點的按鍵層。
#[derive(Clone, Copy)]
pub struct Keys {
    pub step: fn(bool),
    pub text_key: fn(&str, KeyMods) -> bool,
    pub on_combo: fn() -> bool,
    pub ok_key: fn() -> bool,
    pub pan: fn(f32, f32) -> f32,
    pub layer_focused: fn(),
}

/// 能疊在單一視窗上的元件。產生的視窗元件由 `lib.rs` 的 `hosted!` 實作。
pub trait Hosted: ComponentHandle + 'static {
    /// 主視窗（PC 的對話框掛在它上面、開在它中央）。
    #[doc(hidden)]
    const MAIN: bool = false;
    /// PC：開著時先開的視窗都不能操作（design/dialogs §1「強制回應與否」）。
    #[doc(hidden)]
    const BLOCKS: bool = false;
    /// PC：上面開著別的對話框，這個視窗先不能操作。
    #[doc(hidden)]
    fn set_blocked(&self, _on: bool) {}
    /// PC：不能操作時按了一下。
    #[doc(hidden)]
    fn on_blocked_press(&self, _f: Box<dyn Fn()>) {}
    #[doc(hidden)]
    fn item_tree(&self) -> ItemTreeRc;
    /// 疊上來的樣子（`None`＝照 PC 填滿）。只有對話框（繼承 `KDialog`）有；Studio 主視窗佔滿畫面。
    #[doc(hidden)]
    fn stack_layer(&self, _layer: Option<Layer>) {}
    /// 對話框的內容最少要多大（邏輯像素；疊在主視窗上時連四周的留白與標題列）。不是對話框的回 0。
    #[doc(hidden)]
    fn need(&self) -> (f32, f32) {
        (0.0, 0.0)
    }
    /// 標題列的 ✕。
    #[doc(hidden)]
    fn on_stack_close(&self, _f: Box<dyn Fn()>) {}
    /// 有沒有文字框拿到焦點（`typing-changed`；Android 照它開關文字輸入 View）。
    #[doc(hidden)]
    fn on_typing(&self, _f: Box<dyn Fn(bool)>) {}
    /// 打字中的文字框被螢幕鍵盤蓋住時，畫面該往上移多少（[`lift`]；`KStack.lift-for`）。
    #[doc(hidden)]
    fn on_lift_for(&self, _f: fn(f32, f32) -> f32) {}
    /// 接上文字框的復原、重做與右鍵選單（text_menu.rs）。
    #[doc(hidden)]
    fn wire_text(&self) {}
    /// 遙控器在對話框裡的按鍵（`KStack` 的同名回呼）。
    #[doc(hidden)]
    fn on_step(&self, _k: Keys) {}
    /// 觸控尺寸（`Kit.touch`；每個畫面各有一份 `Kit`）。單一視窗＝平板，疊上去之前設。
    #[doc(hidden)]
    fn touch_sizes(&self);
}

/// 換一個視窗能不能操作
type Block = Rc<dyn Fn(bool)>;
/// 位置與大小：（左, 上, 寬, 高），螢幕像素
type Frame = (i32, i32, i32, i32);

/// PC 開著的一個視窗（照開的先後）。元件只記弱參照。
struct Open {
    tree: ItemTreeWeak,
    main: bool,
    blocks: bool,
    visible: Rc<dyn Fn() -> bool>,
    block: Block,
    raise: Rc<dyn Fn()>,
    /// 視窗代號（Windows；視窗真的建好之後才有）
    hwnd: Rc<dyn Fn() -> Option<isize>>,
    /// 視窗的位置與大小、縮放
    frame: Rc<dyn Fn() -> (Frame, f32)>,
    /// 掛到主視窗上了
    owned: Cell<bool>,
}

type OnClose = Box<dyn FnMut() -> slint::CloseRequestResponse>;

thread_local! {
    static SINGLE: Cell<bool> = const { Cell::new(cfg!(target_os = "android")) };
    /// 由下往上；第 0 個是最底下那一層。空的＝視窗上就是最底下那一層。
    static STACK: RefCell<Vec<ItemTreeWeak>> = const { RefCell::new(Vec::new()) };
    /// 先收到一旁的（[`set_aside`]；第 0 個是最底下那一層）。空的＝沒有收
    static ASIDE: RefCell<Vec<ItemTreeWeak>> = const { RefCell::new(Vec::new()) };
    /// 登記的最底下那一層（播放器）
    static BASE: RefCell<Option<ItemTreeWeak>> = const { RefCell::new(None) };
    /// 每一層的關閉處理
    static CLOSE: RefCell<Vec<(ItemTreeWeak, OnClose)>> = const { RefCell::new(Vec::new()) };
    /// 每一層自己的返回鍵處理（[`on_back`]；處理了回真＝不關那一層）
    static BACK: RefCell<Vec<(ItemTreeWeak, OnBack)>> = const { RefCell::new(Vec::new()) };
    /// 換回最底下那一層時要做的事（[`on_base_return`]）
    static BASE_RETURN: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    /// 上面的關掉、換回這一層時要做的事（[`on_return`]）
    static RETURN: RefCell<Vec<(ItemTreeWeak, OnReturn)>> = const { RefCell::new(Vec::new()) };
    /// 焦點剛回到對話框的按鍵層（[`step`]）
    static ON_LAYER: Cell<bool> = const { Cell::new(false) };
    /// PC 開著的視窗，照開的先後
    static WINDOWS: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

type OnBack = Box<dyn FnMut() -> bool>;
type OnReturn = Rc<dyn Fn()>;

/// 有沒有層疊在最底下那一層上面（Java 的返回鍵從 UI 執行緒問，所以放在執行緒之間共用的地方）。
static STACKED: AtomicBool = AtomicBool::new(false);

/// 有文字框拿到焦點與否的去處（Android：開關文字輸入 View，`android.rs` 設；PC 沒設＝不做事）。
static TYPING_HOOK: std::sync::OnceLock<fn(bool)> = std::sync::OnceLock::new();

/// 設定「有文字框拿到焦點與否」的去處（只設一次）。
pub fn set_typing_hook(f: fn(bool)) {
    let _ = TYPING_HOOK.set(f);
}

/// 現在這一層有沒有文字框拿著焦點（[`close_top`] 用）。
static TYPING: AtomicBool = AtomicBool::new(false);

/// 文字框拿著焦點時返回鍵已經送過一次 Esc（還在打字就照常關那一層，Esc 沒人接時不會卡住）。
static ESC_SENT: AtomicBool = AtomicBool::new(false);

/// 照目前這一層的文字框焦點開關（沒有設去處時只記下來）。
pub fn typing(on: bool) {
    TYPING.store(on, Ordering::Release);
    if !on {
        ESC_SENT.store(false, Ordering::Release);
    }
    // 方向鍵走到的文字框先不叫螢幕鍵盤（叫出來就把方向鍵吃掉，走不過去）；按確定才叫（[`text_key`]）
    if !(on && REST.get().is_some()) {
        text_view(on);
    }
}

fn text_view(on: bool) {
    if let Some(f) = TYPING_HOOK.get() {
        f(on);
    }
}

thread_local! {
    /// 正在用方向鍵換欄位：走到文字框也不叫螢幕鍵盤。記著開始時手指放下過幾次，手指碰了就不算了。
    static REST: Cell<Option<i32>> = const { Cell::new(None) };
    static REST_POLL: slint::Timer = slint::Timer::default();
    /// 換過幾次層：排好的「換欄位」到時已經是別的一層就不做
    static LAYER: Cell<u32> = const { Cell::new(0) };
}

/// 用方向鍵換欄位之前：開著的螢幕鍵盤收起來，之後走到的文字框先不叫。
fn rest() {
    let n = crate::touch_down::count();
    // 看不出手指碰過沒有的建置：照原本的，走到就叫
    if n < 0 {
        return;
    }
    if typing_now() {
        text_view(false);
    }
    REST.set(Some(n));
    REST_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(150),
            rest_check,
        );
    });
}

/// 手指碰過了：回到平常的樣子（點的是文字框就叫螢幕鍵盤）。
fn rest_check() {
    if REST.get().is_some_and(|n| n != crate::touch_down::count()) {
        REST.set(None);
        if typing_now() {
            text_view(true);
        }
    }
    // 拿著焦點的元件跟著清單重建不見了（列裡的勾選、下拉）：Slint 沒有焦點時只認 Tab，方向鍵與確定都沒反應。
    // 選單、下拉開著時不管：Slint 把原來的焦點先收著，關掉時自己還回去
    if REST.get().is_some()
        && stacked()
        && let Ok(adapter) = shared()
        && !popup_open(adapter.window())
    {
        let inner = WindowInner::from_pub(adapter.window());
        let lost = inner.focus_item.borrow().upgrade().is_none();
        if lost {
            focus_first(inner);
        }
    }
    // 對話框都關了也不用再看
    if REST.get().is_none() || !stacked() {
        rest_end();
    }
}

/// 拿著焦點的是哪一種元件（按鈕、下拉選單、勾選框…），和它自己。
fn focused() -> Option<(i_slint_core::item_tree::ItemRc, AccessibleRole)> {
    let adapter = shared().ok()?;
    let mut item = WindowInner::from_pub(adapter.window())
        .focus_item
        .borrow()
        .upgrade();
    // 收按鍵的是元件裡面的一層，種類寫在外面那一層
    for _ in 0..6 {
        let i = item?;
        let role = i.accessible_role();
        if role != AccessibleRole::None {
            return Some((i, role));
        }
        item = i.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    None
}

/// 焦點是不是在下拉選單上：上、下鍵在那裡會直接換選項，只是路過也會改到；遙控器按確定才打開它。
fn on_combo() -> bool {
    focused().is_some_and(|(_, r)| r == AccessibleRole::Combobox)
}

/// 遙控器的確定停在下拉選單上：打開它。內建的下拉選單會打開、卻又把這個鍵往外送，
/// 不先攔的話對話框接著就按了主要按鈕。回 false＝停在別的地方，照平常。
fn ok_key() -> bool {
    let Some((item, AccessibleRole::Combobox)) = focused() else {
        return false;
    };
    // 等這一輪的按鍵處理完才打開
    let weak = item.downgrade();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        if let Some(i) = weak.upgrade() {
            i.accessible_action(&i_slint_core::accessibility::AccessibilityAction::Expand);
        }
    });
    true
}

/// 方向鍵換欄位告一段落：之後的文字框照平常叫螢幕鍵盤。
fn rest_end() {
    REST.set(None);
    REST_POLL.with(slint::Timer::stop);
}

/// 換到第幾層了（`KStack.layer-now`：長按的計時拿來認「按下之後換過層」）。
pub(crate) fn layer() -> i32 {
    LAYER.with(|l| i32::from_ne_bytes(l.get().to_ne_bytes()))
}

/// 換了一層（開、關、收到一旁、放回來）：前一層的方向鍵不算數，也沒有文字框拿著焦點。
/// 不清的話，關掉對話框之後，編輯器的原地改字叫不出螢幕鍵盤。
///
/// Slint 換上別的內容時不送「失去焦點」，它自己記的「有文字框拿著焦點」就一直是真：下一層的文字框拿到焦點時
/// 沒有變化、不會通知，螢幕鍵盤叫不出來。所以連它記的一起清掉，等這一輪做完再對一次。
fn layer_changed() {
    LAYER.set(LAYER.get().wrapping_add(1));
    rest_end();
    typing(false);
    if let Ok(adapter) = shared() {
        WindowInner::from_pub(adapter.window()).set_text_input_focused(false);
    }
    slint::Timer::single_shot(std::time::Duration::ZERO, typing_sync);
}

/// 換層的同一輪就有文字框拿到焦點（一打開就停在搜尋字的視窗）：前後都是真，元件不會通知，這裡補。
fn typing_sync() {
    if !typing_now()
        && shared().is_ok_and(|a| WindowInner::from_pub(a.window()).text_input_focused())
    {
        typing(true);
    }
}

/// 這台是電視：會到 App 的方向鍵都是遙控器按的（螢幕鍵盤開著時由它收走）。
static TV: AtomicBool = AtomicBool::new(false);

/// 開程式時問一次系統（Android）。
pub fn set_tv(on: bool) {
    TV.store(on, Ordering::Release);
}

/// 對話框的文字框拿著焦點時的一個鍵；回 true＝這裡用掉了，不往下送。
///
/// - 上、下：方向鍵走過來的（電視上一律）換到別的欄位，單行、多行都一樣——文字框會自己吃掉方向鍵，不攔就走不出去。
///   其他時候不攔：平板接實體鍵盤時，數字框的加減、長文字的捲動照舊。
/// - 確定：方向鍵走過來的，第一下是叫出螢幕鍵盤。
/// - 直接打字：叫回輸入法（打得出中文、日文），之後的 Enter 照平常。
fn text_key(text: &str, m: KeyMods) -> bool {
    use slint::platform::Key;
    if !typing_now() {
        return false;
    }
    let is = |k: Key| text == slint::SharedString::from(k).as_str();
    let plain = !m.shift && !m.command;
    let resting = REST.get().is_some();
    if is(Key::UpArrow) || is(Key::DownArrow) {
        if plain && (resting || TV.load(Ordering::Acquire)) {
            step(is(Key::UpArrow));
            return true;
        }
        return false;
    }
    if !resting {
        return false;
    }
    if is(Key::Return) && plain {
        if !m.repeat {
            rest_end();
            text_view(true);
        }
        return true;
    }
    let others = [
        Key::LeftArrow,
        Key::RightArrow,
        Key::Tab,
        Key::Backtab,
        Key::Shift,
        Key::Control,
        Key::Alt,
        Key::Meta,
        Key::Escape,
        Key::Back,
    ];
    if !m.command && !others.into_iter().any(is) {
        rest_end();
        text_view(true);
    }
    false
}

/// 現在這一層有沒有文字框拿著焦點。
pub fn typing_now() -> bool {
    TYPING.load(Ordering::Acquire)
}

/// 文字框和鍵盤之間留多少（文字框的外框比裡面的文字高一點）。
const LIFT_GAP: f32 = 20.0;

/// 打字中的文字框被螢幕鍵盤蓋住時，這一層該往上移多少。`now`：現在已經往上移多少；`keyboard`：鍵盤的上緣。
/// Slint 只會捲動文字框外面的捲動區；歌詞表上的改字框、對話框的欄位不在捲動區裡，要整個畫面往上移才看得到。
#[must_use]
pub fn lift(now: f32, keyboard: f32) -> f32 {
    use slint::private_unstable_api::re_exports::TextInput;
    let Ok(adapter) = shared() else { return now };
    let inner = WindowInner::from_pub(adapter.window());
    let Some(item) = inner.focus_item.borrow().upgrade() else {
        return now;
    };
    let Some(input) = item.downcast::<TextInput>() else {
        return now;
    };
    let area = item.geometry();
    let top = item.map_to_window(area.origin).y;
    let input = input.as_pin_ref();
    let (top, bottom) = if input.single_line() {
        (top, top + area.size.height)
    } else {
        let text = input.text();
        let at = input.cursor_position(&text);
        caret_line(&text, at, top, area.size.height)
    };
    lift_to(now, top, bottom, keyboard)
}

/// 多行的文字框：游標那一行大概的上緣與下緣（照換行數估；一行的高度取不到，最多當作 28 px）。
fn caret_line(text: &str, at: usize, top: f32, height: f32) -> (f32, f32) {
    let count = |s: &str| s.bytes().filter(|b| *b == b'\n').count() as f32;
    let line = (height / (count(text) + 1.0)).min(28.0);
    let y = top + line * count(text.get(..at).unwrap_or(text));
    (y, y + line)
}

/// 看得到就不動（免得打字時畫面跳來跳去）；看不到才移到剛好在鍵盤上面，最多移到那一行還在畫面裡。
/// `top`、`bottom` 是現在畫面上的位置（已經往上移了 `now`）。
fn lift_to(now: f32, top: f32, bottom: f32, keyboard: f32) -> f32 {
    if top >= 0.0 && bottom + LIFT_GAP / 2.0 <= keyboard {
        return now;
    }
    let (top, bottom) = (top + now, bottom + now);
    (bottom + LIFT_GAP - keyboard).min(top - LIFT_GAP).max(0.0)
}

/// 走到的欄位前後各留多少，看得出還有別的。
const PAN_GAP: f32 = 24.0;
/// 往回走時上面多留一些：走到第一列就回到原位，標題列看得到。
const PAN_TOP: f32 = 80.0;

/// 對話框比畫面高、方向鍵走到畫面外的欄位時，這一層該往上移多少（`KStack.pan-for`）。`now`：現在已經往上移多少；
/// `screen`：畫面的高。
fn pan(now: f32, screen: f32) -> f32 {
    let Ok(adapter) = shared() else { return now };
    let inner = WindowInner::from_pub(adapter.window());
    let Some(item) = inner.focus_item.borrow().upgrade() else {
        return now;
    };
    let area = item.geometry();
    let top = item.map_to_window(area.origin).y;
    pan_to(now, top, top + area.size.height, screen)
}

/// 看得到就不動；看不到才移到剛好看得到。比畫面還高的（按鍵層、大的清單）不動。
/// `top`、`bottom` 是現在畫面上的位置（已經往上移了 `now`）。
fn pan_to(now: f32, top: f32, bottom: f32, screen: f32) -> f32 {
    if bottom - top + 2.0 * PAN_GAP > screen {
        now
    } else if bottom + PAN_GAP > screen {
        now + bottom + PAN_GAP - screen
    } else if top < PAN_GAP {
        (now + top - PAN_TOP)
            .max(now + bottom + PAN_GAP - screen)
            .max(0.0)
    } else {
        now
    }
}

/// 疊的紀錄變了之後更新 [`STACKED`]。
fn publish() {
    let on = STACK.with(|s| s.borrow().len() > 1);
    STACKED.store(on, Ordering::Release);
}

/// 有沒有 Studio 或對話框疊在播放器上（任何執行緒都可以問）。
pub fn stacked() -> bool {
    STACKED.load(Ordering::Acquire)
}

/// 單一視窗模式開或關（Android 預設開；PC 的測試用來模擬）。疊到一半的紀錄清掉。
pub fn single_window(on: bool) {
    SINGLE.with(|s| s.set(on));
    STACK.with(|s| s.borrow_mut().clear());
    ASIDE.with(|a| a.borrow_mut().clear());
    BASE.with(|b| *b.borrow_mut() = None);
    CLOSE.with(|c| c.borrow_mut().clear());
    BACK.with(|b| b.borrow_mut().clear());
    RETURN.with(|r| r.borrow_mut().clear());
    WINDOWS.with(|w| w.borrow_mut().clear());
    publish();
}

pub(crate) fn single() -> bool {
    SINGLE.with(Cell::get)
}

/// 單一視窗模式下整個 App 共用的那一個視窗（Android 後端與測試平台每次都回同一個）。
fn shared() -> Result<std::rc::Rc<dyn WindowAdapter>, slint::PlatformError> {
    // Slint 1.19 起改成從目前的 context 建（1.18 是 private_unstable_api::create_window_adapter）
    slint::private_unstable_api::ensure_context()?.create_window_adapter()
}

fn same(a: &ItemTreeWeak, b: &ItemTreeRc) -> bool {
    a.upgrade().is_some_and(|a| VRc::ptr_eq(&a, b))
}

thread_local! {
    /// 給人看過的視窗（[`opened_before`]）
    static OPENED: RefCell<Vec<ItemTreeWeak>> = const { RefCell::new(Vec::new()) };
    /// 接了關閉處理的視窗（PC；[`on_close`]）
    static CLOSES: RefCell<Vec<ItemTreeWeak>> = const { RefCell::new(Vec::new()) };
}

/// 這個畫面自己。
#[doc(hidden)]
pub fn weak_tree<C: Hosted>(c: &C) -> ItemTreeWeak {
    VRc::downgrade(&c.item_tree())
}

/// 這個視窗以前打開過嗎；沒有就記下來。不看「作業系統的視窗建好了沒有」：程式一啟動就建好元件的（關於、說明、授權），
/// 事件迴圈一開始就會先把視窗建好，還沒有給人看過。
fn opened_before(me: &ItemTreeRc) -> bool {
    OPENED.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|w| w.upgrade().is_some());
        let again = o.iter().any(|w| same(w, me));
        if !again {
            o.push(VRc::downgrade(me));
        }
        again
    })
}

/// 把視窗上現在的內容登記成最底下那一層（播放器顯示之後呼叫）。Studio 在顯示之前就建好、
/// 而且碰過 `window` 的對話框會先把畫面換掉，有登記才不會把它誤當成底層。PC 什麼都不做。
pub fn remember_base() {
    if !single() {
        return;
    }
    let base = shared()
        .ok()
        .and_then(|a| WindowInner::from_pub(a.window()).try_component());
    BASE.with(|b| *b.borrow_mut() = base.as_ref().map(VRc::downgrade));
}

/// 把這個畫面直接放上視窗、登記成最底下那一層（疊的紀錄清掉）。出圖時用：同一個繪製視窗輪流畫，
/// 要疊之前先把 Studio 主視窗放回去。PC 什麼都不做。
pub fn set_base<C: Hosted>(c: &C) -> Result<(), slint::PlatformError> {
    if !single() {
        return Ok(());
    }
    let me = c.item_tree();
    let _ = c.window();
    let adapter = shared()?;
    WindowInner::from_pub(adapter.window()).set_component(&me);
    STACK.with(|s| s.borrow_mut().clear());
    publish();
    BASE.with(|b| *b.borrow_mut() = Some(VRc::downgrade(&me)));
    adapter.window().show()
}

/// 對話框在 PC 上的建議大小（照 PC 填滿時量；邏輯像素）。
fn preferred(tree: &ItemTreeRc) -> (f32, f32) {
    let t = VRc::borrow_pin(tree);
    let h = t.as_ref().layout_info(Orientation::Horizontal);
    let v = t.as_ref().layout_info(Orientation::Vertical);
    (h.preferred_bounded(), v.preferred_bounded())
}

/// 在 PC 上打開時的大小（邏輯像素）：視窗照它開。
#[must_use]
pub fn opening_size<C: Hosted>(c: &C) -> (f32, f32) {
    preferred(&c.item_tree())
}

/// 疊在畫面上時用的建議大小。沒有自己寫建議大小的對話框，第二次打開時量到的是它上次佔的整個畫面
/// （疊上去的對話框和畫面一樣大）：那不是建議，回 0＝照內容，不然會被拉成整個畫面高。
fn preferred_stacked(tree: &ItemTreeRc) -> (f32, f32) {
    let own = ItemRc::new_root(tree.clone()).geometry().size;
    let (w, h) = preferred(tree);
    let or_content = |v: f32, filled: f32| if (v - filled).abs() < 0.5 { 0.0 } else { v };
    (or_content(w, own.width), or_content(h, own.height))
}

/// 這個畫面最少要多大（邏輯像素）才放得下全部的內容；比視窗大＝有東西被切到畫面外面。
#[cfg(all(windows, feature = "blueprint"))]
pub fn needed<C: Hosted>(c: &C) -> (f32, f32) {
    let me = c.item_tree();
    let t = VRc::borrow_pin(&me);
    let of = |o| t.as_ref().layout_info(o).min;
    // 對話框自己寫了最小的大小時，上面那個是它寫的值、不是內容要的；內容要的由 KDialog 報
    let need = c.need();
    (
        of(Orientation::Horizontal).max(need.0),
        of(Orientation::Vertical).max(need.1),
    )
}

// ---- PC：開著的對話框擋住先開的視窗 ----

/// 最後開的那個會擋的（還看得見的），在清單裡的位置。
fn top_blocking(list: &[Open]) -> Option<usize> {
    list.iter().rposition(|x| x.blocks && (x.visible)())
}

/// 算一次每個視窗能不能操作：會擋的對話框之前開的都不能，它自己和之後開的可以。
fn apply_blocked() {
    let now: Vec<(Block, bool)> = WINDOWS.with(|w| {
        let w = w.borrow();
        let top = top_blocking(&w);
        w.iter()
            .enumerate()
            .map(|(i, x)| (x.block.clone(), top.is_some_and(|t| i < t)))
            .collect()
    });
    for (block, on) in now {
        block(on);
    }
}

fn register<C: Hosted>(c: &C) {
    let me = c.item_tree();
    let (w1, w2, w3) = (c.as_weak(), c.as_weak(), c.as_weak());
    let (w4, w5) = (c.as_weak(), c.as_weak());
    let open = Open {
        tree: VRc::downgrade(&me),
        main: C::MAIN,
        blocks: C::BLOCKS,
        visible: Rc::new(move || w1.upgrade().is_some_and(|c| c.window().is_visible())),
        block: Rc::new(move |on| {
            if let Some(c) = w2.upgrade() {
                c.set_blocked(on);
            }
        }),
        raise: Rc::new(move || {
            if let Some(c) = w3.upgrade() {
                crate::raise(c.window());
                crate::flash(c.window());
            }
        }),
        hwnd: Rc::new(move || w4.upgrade().and_then(|c| crate::native_handle(c.window()))),
        frame: Rc::new(move || {
            w5.upgrade().map_or(((0, 0, 0, 0), 1.0), |c| {
                let w = c.window();
                let (p, s) = (w.position(), w.size());
                let px = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
                ((p.x, p.y, px(s.width), px(s.height)), w.scale_factor())
            })
        }),
        owned: Cell::new(false),
    };
    let weak = VRc::downgrade(&me);
    c.on_blocked_press(Box::new(move || {
        if let Some(t) = weak.upgrade() {
            refused_tree(&t);
        }
    }));
    WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        w.retain(|x| x.tree.upgrade().is_some() && !same(&x.tree, &me));
        w.push(open);
    });
    apply_blocked();
}

fn refused_tree(me: &ItemTreeRc) -> bool {
    let top = WINDOWS.with(|w| {
        let w = w.borrow();
        let i = w.iter().position(|x| same(&x.tree, me))?;
        let t = top_blocking(&w)?;
        (i < t).then(|| w[t].raise.clone())
    });
    // 借用放掉之後才叫：帶到前面會發視窗事件
    top.map(|raise| raise()).is_some()
}

/// 這個視窗正被開著的對話框擋著嗎；是的話把對話框帶到前面（呼叫的那一方就不做了）。單一視窗時一律不是。
pub fn refused<C: Hosted>(c: &C) -> bool {
    !single() && refused_tree(&c.item_tree())
}

/// 最上面那個看得見的視窗的代號（系統的訊息框、檔案對話框掛在它上面；沒有時 0）。
#[must_use]
pub fn top_hwnd() -> isize {
    // 當掉時的錯誤框也會問：正在改清單的話當作沒有
    WINDOWS
        .with(|w| {
            w.try_borrow().ok().and_then(|w| {
                w.iter()
                    .rev()
                    .filter(|x| (x.visible)())
                    .find_map(|x| (x.hwnd)())
            })
        })
        .unwrap_or(0)
}

/// 這個視窗正被開著的對話框擋著嗎（只問，不把對話框帶到前面）。
pub fn blocked<C: Hosted>(c: &C) -> bool {
    let me = c.item_tree();
    !single()
        && WINDOWS.with(|w| {
            let w = w.borrow();
            let i = w.iter().position(|x| same(&x.tree, &me));
            i.zip(top_blocking(&w)).is_some_and(|(i, t)| i < t)
        })
}

/// 能不能操作、位置與大小、掛在主視窗上了沒（[`describe`]）。
type Described = (bool, Frame, bool);

/// 測試用：開著的視窗，照開的先後。
#[doc(hidden)]
#[must_use]
pub fn describe() -> Vec<Described> {
    WINDOWS.with(|w| {
        let w = w.borrow();
        let top = top_blocking(&w);
        w.iter()
            .enumerate()
            .filter(|(_, x)| (x.visible)())
            .map(|(i, x)| (top.is_none_or(|t| i >= t), (x.frame)().0, x.owned.get()))
            .collect()
    })
}

/// 主視窗每一格叫一次：從標題列的 ✕ 自己關掉的拿掉；剛建好的對話框掛到主視窗上（視窗到事件迴圈裡才真的建立）。
pub fn sweep() {
    if single() {
        return;
    }
    let gone = WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        let n = w.len();
        w.retain(|x| x.tree.upgrade().is_some() && (x.visible)());
        w.len() != n
    });
    if gone {
        apply_blocked();
    }
    WINDOWS.with(|w| {
        let w = w.borrow();
        if w.iter().all(|x| x.main || x.owned.get()) {
            return;
        }
        let Some(main) = w.iter().find(|x| x.main).and_then(|x| (x.hwnd)()) else {
            return;
        };
        for x in w.iter().filter(|x| !x.main && !x.owned.get()) {
            if let Some(h) = (x.hwnd)() {
                crate::set_owner(h, main);
                x.owned.set(true);
            }
        }
    });
}

/// 主視窗現在在哪個螢幕（中心點在哪裡就算哪裡）；沒有主視窗（桌面歌詞）、縮到最小時 None。
#[cfg(windows)]
fn main_monitor() -> Option<karastella_shell::screen::Monitor> {
    let frame = WINDOWS.with(|w| {
        w.borrow()
            .iter()
            .find(|x| x.main && (x.visible)())
            .map(|x| x.frame.clone())
    })?;
    let ((x, y, w, h), _) = frame();
    karastella_shell::screen::monitor_at(
        i64::from(x) + i64::from(w) / 2,
        i64::from(y) + i64::from(h) / 2,
    )
}

/// 開在主視窗中央（design/dialogs §1；放不下時退到螢幕可用範圍裡）。會擋的每次都置中；不擋的（尋找、批次、說明）
/// 只有第一次，之後留在你放的地方（`again`＝以前打開過）。沒有主視窗（桌面歌詞）時照系統的預設。
/// `kept`：大小改成記住的時候是多大（邏輯像素）。
fn center<C: Hosted>(c: &C, again: bool, kept: Option<(f32, f32)>) {
    if C::MAIN || c.window().is_visible() || (again && !C::BLOCKS) {
        return;
    }
    let made = crate::has_native_window(c.window());
    let main = WINDOWS.with(|w| {
        let w = w.borrow();
        w.iter()
            .find(|x| x.main)
            .map(|x| (x.frame.clone(), x.hwnd.clone()))
    });
    let Some((frame, hwnd)) = main else {
        return;
    };
    let (at, scale) = frame();
    if at.2 == 0 || at.3 == 0 {
        return;
    }
    let (w, h) = kept.unwrap_or_else(|| {
        if made {
            // 建好的視窗，實體像素照它現在那個螢幕的縮放比例；主視窗可能已經在另一個螢幕上
            let s = c.window().size().to_logical(c.window().scale_factor());
            (s.width, s.height)
        } else {
            preferred(&c.item_tree())
        }
    });
    let size = ((w * scale) as i32, (h * scale) as i32);
    let title = (TITLE_BAR * scale) as i32;
    let area = crate::work_area(hwnd());
    // 比螢幕的可用範圍大（筆電的小螢幕）：縮到放得下，內容自己捲，下面的按鈕才看得到
    let mut size = size;
    if let Some(a) = area {
        let fit = fitted(size, a, title);
        if fit != size {
            size = fit;
            // 還沒顯示的視窗自己的縮放比例一律是 1：用邏輯像素給
            let k = scale.max(0.1);
            c.window().set_size(slint::LogicalSize::new(
                size.0 as f32 / k,
                size.1 as f32 / k,
            ));
        }
    }
    let (px, py) = centered(at, (size.0, size.1 + title), area);
    c.window()
        .set_position(slint::PhysicalPosition::new(px, py));
}

/// 記住的大小與位置（design/dialogs §1、settings §9.2；介面狀態檔的 `windows_slint`，Qt 版 `winpos.py` 的 `windows` 各記各的）。
#[cfg(windows)]
mod kept {
    use std::cell::RefCell;
    use std::rc::Rc;

    use karastella_core::sandbox::ConfigDir;
    use karastella_shell::screen::{Monitor, monitor_at, monitors};
    use serde_json::{Value, json};

    /// 介面狀態檔裡的鍵。
    const STATE_KEY: &str = "windows_slint";

    /// （設定資料夾；測試沒有, 每個視窗的位置與大小）
    type Kept = (Option<Rc<ConfigDir>>, serde_json::Map<String, Value>);
    thread_local! {
        /// 有沒有開始記（測試不記）；寫到哪個設定資料夾（沒有＝只在這次執行記）；每個視窗的
        static KEPT: RefCell<Option<Kept>> =
            const { RefCell::new(None) };
        /// 每個對話框打開的那一刻，主視窗在哪個螢幕（[`opened`]）
        static MAIN_AT_OPEN: RefCell<std::collections::HashMap<&'static str, String>> =
            RefCell::new(std::collections::HashMap::new());
    }

    /// 對話框要打開了：記下主視窗在哪個螢幕。關掉時才分得出是主視窗搬走了，還是使用者把對話框放到別的螢幕。
    pub fn opened(key: &'static str) {
        MAIN_AT_OPEN.with(|m| match super::main_monitor() {
            Some(main) => m.borrow_mut().insert(key, main.id()),
            None => m.borrow_mut().remove(key),
        });
    }

    /// 讀進記住的，之後關掉時寫回。
    pub fn remember_in(dir: Option<Rc<ConfigDir>>) {
        let map = dir
            .as_deref()
            .and_then(|d| {
                karastella_core::settings::files::load_ui_state(d, std::time::SystemTime::now())
                    .state
                    .get(STATE_KEY)
                    .and_then(Value::as_object)
                    .cloned()
            })
            .unwrap_or_default();
        KEPT.with(|k| *k.borrow_mut() = Some((dir, map)));
    }

    /// 視窗的名稱（`StudioExportDialog`）。
    pub fn key_of<C>() -> &'static str {
        let n = std::any::type_name::<C>();
        n.rsplit("::").next().unwrap_or(n)
    }

    fn px(v: u32) -> i32 {
        i32::try_from(v).unwrap_or(i32::MAX)
    }

    /// 記下現在的大小（邏輯像素，換到倍率不同的螢幕時大小感覺一樣）與位置（離那個螢幕左上角多遠）。
    pub fn note(key: &str, win: &slint::Window) {
        // 已經收起來的問不到位置；縮到最小時的位置、全螢幕（快速打點）的大小不是使用者放的
        if KEPT.with(|k| k.borrow().is_none())
            || win.is_minimized()
            || win.is_fullscreen()
            || !win.is_visible()
        {
            return;
        }
        let (p, s) = (win.position(), win.size());
        if s.width == 0 || s.height == 0 {
            return;
        }
        let center = (
            i64::from(p.x) + i64::from(s.width) / 2,
            i64::from(p.y) + i64::from(s.height) / 2,
        );
        let Some(m) = monitor_at(center.0, center.1) else {
            return;
        };
        // 選單列在視窗建好之後才掛上去、佔掉內容區的一條：記的是連選單列的高，下次照它開，掛上去之後就和現在一樣高
        // （不加的話，每開一次就矮一條選單列）
        let menu = crate::native_handle(win).map_or(0, karastella_shell::winutil::menu_height);
        let l = slint::PhysicalSize::new(s.width, s.height + u32::try_from(menu).unwrap_or(0))
            .to_logical(win.scale_factor());
        let now = json!({
            "screen": m.id(),
            "x": i64::from(p.x) - m.area.0,
            "y": i64::from(p.y) - m.area.1,
            "w": l.width.round(),
            "h": l.height.round(),
            "max": false,
        });
        let old = KEPT.with(|k| {
            k.borrow()
                .as_ref()
                .and_then(|(_, map)| map.get(key).filter(|v| place_of(v).is_some()).cloned())
        });
        let main = super::main_monitor().map(|m| m.id());
        let at_open = MAIN_AT_OPEN.with(|m| m.borrow().get(key).cloned());
        let v = noted(
            now,
            old,
            win.is_maximized(),
            main.as_deref(),
            at_open.as_deref(),
        );
        let dir = KEPT.with(|k| {
            let mut k = k.borrow_mut();
            let (dir, map) = k.as_mut()?;
            // 沒變就不寫檔
            if map.get(key) == Some(&v) {
                return None;
            }
            map.insert(key.into(), v.clone());
            dir.clone().map(|d| (d, v))
        });
        let Some((d, v)) = dir else { return };
        let mut st =
            karastella_core::settings::files::load_ui_state(&d, std::time::SystemTime::now()).state;
        // 只換這一個視窗的：別的程式記的不拿開程式時讀到的蓋回去；看不懂的欄位留著
        let mut windows = match st.remove(STATE_KEY) {
            Some(Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        };
        karastella_core::settings::files::merge_into(&mut windows, key, v);
        st.insert(STATE_KEY.into(), Value::Object(windows));
        if let Err(e) = karastella_core::settings::files::save_ui_state(&d, &st) {
            eprintln!("介面狀態存不進去：{}", e.diagnostic().code);
        }
    }

    /// 要記下的那一筆。最大化時的大小就是螢幕：還原之後的大小與位置照之前記的（`old`），螢幕照現在的——
    /// 在另一個螢幕最大化之後關掉，下次要開在那個螢幕。`main`：主視窗在哪個螢幕；關掉時在同一個的，之後跟著主視窗
    /// （[`Place::left_behind`]）。`at_open`：打開的那一刻主視窗在哪個螢幕；對話框還在那裡＝開著時搬走的是主視窗，一樣算在一起。
    fn noted(
        now: Value,
        old: Option<Value>,
        maximized: bool,
        main: Option<&str>,
        at_open: Option<&str>,
    ) -> Value {
        let screen = now["screen"].clone();
        let mut v = old.filter(|_| maximized).unwrap_or(now);
        v["max"] = json!(maximized);
        if let Some(main) = main {
            let on = screen.as_str();
            v["with_main"] = json!(on == Some(main) || (at_open.is_some() && on == at_open));
        }
        v["screen"] = screen;
        v
    }

    /// 一個視窗記住的：螢幕、離它左上角多遠、邏輯大小、是不是最大化。
    #[derive(Clone, Debug, PartialEq)]
    pub struct Place {
        pub screen: String,
        pub x: i64,
        pub y: i64,
        pub w: f32,
        pub h: f32,
        pub max: bool,
        /// 關掉時和主視窗在同一個螢幕（沒有記的舊紀錄也這樣算）
        pub with_main: bool,
    }

    impl Place {
        /// 上次和主視窗在同一個螢幕、主視窗現在換了螢幕（`main`）：照舊的位置會開在另一個螢幕上，看不到、主視窗又被它擋著。
        pub fn left_behind(&self, main: Option<&Monitor>) -> bool {
            self.with_main && main.is_some_and(|m| m.id() != self.screen)
        }
    }

    fn kept_place(key: &str) -> Option<Place> {
        KEPT.with(|k| {
            k.borrow()
                .as_ref()
                .and_then(|(_, map)| map.get(key).and_then(place_of))
        })
    }

    /// 這個視窗要跟著主視窗換螢幕嗎（這次執行裡開過的也一樣）。
    pub fn follows(key: &str) -> bool {
        kept_place(key).is_some_and(|p| p.left_behind(super::main_monitor().as_ref()))
    }

    pub fn place_of(v: &Value) -> Option<Place> {
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        #[allow(clippy::cast_possible_truncation)]
        Some(Place {
            screen: v.get("screen")?.as_str()?.to_string(),
            x: n("x")? as i64,
            y: n("y")? as i64,
            w: (n("w")? as f32).clamp(50.0, 20_000.0),
            h: (n("h")? as f32).clamp(50.0, 20_000.0),
            max: v.get("max").and_then(Value::as_bool).unwrap_or(false),
            with_main: v.get("with_main").and_then(Value::as_bool).unwrap_or(true),
        })
    }

    /// 放在哪裡（實體像素）：那個螢幕還在才有；整個視窗（含標題列）要在可用範圍裡。
    pub fn position(
        p: &Place,
        all: &[Monitor],
        size: (i32, i32),
        title: i32,
    ) -> Option<(i32, i32)> {
        let m = all.iter().find(|m| m.id() == p.screen)?;
        let (ax, ay, aw, ah) = m.work;
        // 檔案裡的數字可能是任何值：加法一律不溢位
        let clamp = |v: i64, lo: i64, room: i64, len: i64| v.min(lo + room - len).max(lo);
        let high = i64::from(size.1) + i64::from(title);
        let x = clamp(m.area.0.saturating_add(p.x), ax, aw, i64::from(size.0));
        let y = clamp(m.area.1.saturating_add(p.y), ay, ah, high);
        Some((i32::try_from(x).ok()?, i32::try_from(y).ok()?))
    }

    /// 照記住的放的結果。
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Placed {
        /// 位置照記住的放好了（沒有的話照原本的規則）
        pub at: bool,
        /// 大小改成了多少（邏輯像素）
        pub size: Option<(f32, f32)>,
    }

    /// 照記住的放（還沒顯示時叫）。沒記過、那個螢幕不在了、主視窗換了螢幕時位置沒有放（照原本的規則，大小照記的）。
    /// `resizable`＝視窗的大小可以改（不能改的不套記住的大小：內容換了語言、字級，大小要照內容）。
    /// `least`：內容最少要多大；記住的比它小時不照記的——換了語言、內容變多時，照舊的會切到按鈕。大小都是邏輯像素。
    pub fn place(
        key: &str,
        win: &slint::Window,
        resizable: bool,
        now: (f32, f32),
        least: (f32, f32),
    ) -> Placed {
        let Some(p) = kept_place(key) else {
            return Placed::default();
        };
        let all = monitors();
        let main = super::main_monitor();
        let follow = main.as_ref().filter(|m| p.left_behind(Some(m)));
        let m = follow
            .or_else(|| all.iter().find(|m| m.id() == p.screen))
            .or_else(|| all.iter().find(|m| m.primary));
        // 還沒顯示過的視窗，自己的縮放比例一律是 1（系統建好視窗才知道）：照要放的那個螢幕算
        let k = m
            .map_or_else(|| win.scale_factor(), Monitor::scale)
            .max(0.1);
        let mut l = slint::LogicalSize::new(now.0, now.1);
        if resizable {
            l = slint::LogicalSize::new(p.w.max(least.0), p.h.max(least.1));
            // 在大螢幕上記的大小，換到小螢幕時縮到放得下，下面的按鈕才看得到
            if let Some(m) = m {
                l.width = l.width.min(m.work.2 as f32 / k);
                l.height = l
                    .height
                    .min((m.work.3 as f32 / k - super::TITLE_BAR).max(1.0));
            }
            win.set_size(l);
        }
        let s = l.to_physical(k);
        let at = if follow.is_some() {
            None
        } else {
            position(
                &p,
                &all,
                (px(s.width), px(s.height)),
                (super::TITLE_BAR * k) as i32,
            )
        };
        if let Some((x, y)) = at {
            win.set_position(slint::PhysicalPosition::new(x, y));
        }
        if p.max && resizable {
            win.set_maximized(true);
        }
        Placed {
            at: at.is_some(),
            size: resizable.then_some((l.width, l.height)),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn monitor(name: &str, area: (i64, i64, i64, i64)) -> Monitor {
            Monitor {
                device: String::new(),
                name: name.into(),
                model: String::new(),
                serial: String::new(),
                area,
                work: (area.0, area.1, area.2, area.3 - 48),
                primary: area.0 == 0,
                dpi: 96,
            }
        }

        #[test]
        fn maximizing_on_another_screen_moves_the_record_there() {
            let old = json!({"screen": "左", "x": 100, "y": 50, "w": 640.0, "h": 480.0, "max": false, "with_main": true, "k": 1});
            let now =
                json!({"screen": "右", "x": 0, "y": 0, "w": 2560.0, "h": 1400.0, "max": false});
            // 在右邊的螢幕（主視窗也在那裡）最大化：還原之後的大小照舊，螢幕是右邊、和主視窗在一起；看不懂的欄位留著
            assert_eq!(
                noted(now.clone(), Some(old.clone()), true, Some("右"), None),
                json!({"screen": "右", "x": 100, "y": 50, "w": 640.0, "h": 480.0, "max": true, "with_main": true, "k": 1})
            );
            // 主視窗在左邊：使用者自己放到右邊的
            let v = noted(now.clone(), Some(old.clone()), true, Some("左"), Some("左"));
            assert_eq!(
                (&v["screen"], &v["with_main"]),
                (&json!("右"), &json!(false))
            );
            // 沒有最大化：照現在的；第一次就最大化：沒有舊的可以照
            assert_eq!(
                noted(now.clone(), Some(old), false, Some("右"), None)["w"],
                2560.0
            );
            assert_eq!(noted(now, None, true, None, None)["max"], true);
        }

        /// 對話框開著時搬走的是主視窗：對話框沒有動過，照樣算和主視窗在一起。
        #[test]
        fn moving_the_main_window_away_keeps_the_dialog_with_it() {
            let on = |screen: &str, main: &str, at_open: Option<&str>| {
                let now = json!({"screen": screen, "x": 0, "y": 0, "w": 640.0, "h": 480.0});
                noted(now, None, false, Some(main), at_open)["with_main"] == json!(true)
            };
            assert!(on("左", "左", Some("左")));
            assert!(on("左", "右", Some("左")));
            assert!(!on("右", "左", Some("左")));
            assert!(on("右", "右", Some("左")));
            assert!(!on("左", "右", None));
        }

        #[test]
        fn a_window_comes_back_to_its_screen_and_never_off_it() {
            let two = [
                monitor("左", (0, 0, 1920, 1080)),
                monitor("右", (1920, 0, 2560, 1440)),
            ];
            let v = json!({"screen": two[1].id(), "x": 100, "y": 50, "w": 640.0, "h": 480.0});
            let p = place_of(&v).expect("讀得懂");
            assert_eq!(position(&p, &two, (640, 480), 32), Some((2020, 50)));
            // 記的位置會跑出去：推回可用範圍裡
            let far = Place {
                x: 2500,
                y: 1400,
                ..p.clone()
            };
            assert_eq!(
                position(&far, &two, (640, 480), 32),
                Some((1920 + 2560 - 640, 1440 - 48 - 512))
            );
            // 那個螢幕拔掉了：不照記的位置
            assert_eq!(position(&p, &two[..1], (640, 480), 32), None);
            // 檔案裡的數字大得離譜：不出錯，照樣在可用範圍裡
            let huge = Place {
                x: i64::MAX,
                y: i64::MIN,
                ..p.clone()
            };
            assert_eq!(
                position(&huge, &two, (640, 480), 32),
                Some((1920 + 2560 - 640, 0))
            );
            // 主視窗換了螢幕：上次在一起的（含沒有記的舊紀錄）跟過去；你自己放到別的螢幕的留在那裡
            assert!(!p.left_behind(Some(&two[1])) && !p.left_behind(None));
            assert!(p.left_behind(Some(&two[0])));
            let apart = Place {
                with_main: false,
                ..p.clone()
            };
            assert!(!apart.left_behind(Some(&two[0])));
            // 壞的紀錄當作沒有
            assert_eq!(place_of(&json!({"screen": "x", "x": "a"})), None);
            assert_eq!(key_of::<Place>(), "Place");
        }
    }
}

/// 開始記視窗與對話框的大小與位置（`dir`：寫介面狀態檔的設定資料夾；沒有時只在這次執行記）。
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn remember_places(dir: Option<Rc<karastella_core::sandbox::ConfigDir>>) {
    #[cfg(windows)]
    kept::remember_in(dir);
}

/// 記下這個視窗現在的大小與位置（自己管顯示的視窗用：桌面歌詞設定）。
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn note_place(key: &str, win: &slint::Window) {
    #[cfg(windows)]
    kept::note(key, win);
}

/// 照記住的大小與位置放（顯示之前叫；`now`＝沒記過時的大小，邏輯像素）。
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn restore_place(key: &str, win: &slint::Window, now: (f32, f32)) {
    #[cfg(windows)]
    kept::place(key, win, true, now, (0.0, 0.0));
}

/// 對話框、主視窗照記住的放（[`show`] 在顯示之前叫）。不擋的（尋找、批次、說明）只有第一次，之後留在你放的地方。
#[cfg(windows)]
fn place_kept<C: Hosted>(c: &C, again: bool, made: bool) -> kept::Placed {
    if again && !C::BLOCKS {
        return kept::Placed::default();
    }
    let tree = c.item_tree();
    let (resizable, least) = {
        let t = VRc::borrow_pin(&tree);
        let (h, v) = (
            t.as_ref().layout_info(Orientation::Horizontal),
            t.as_ref().layout_info(Orientation::Vertical),
        );
        (h.max > h.min + 1.0 || v.max > v.min + 1.0, (h.min, v.min))
    };
    let now = if made {
        let s = c.window().size().to_logical(c.window().scale_factor());
        (s.width, s.height)
    } else {
        preferred(&tree)
    };
    kept::place(kept::key_of::<C>(), c.window(), resizable, now, least)
}

/// 標題列大約的高（邏輯像素）：視窗的大小不含它，置中與放不放得下要算進去。
const TITLE_BAR: f32 = 32.0;

/// 視窗的大小縮到可用範圍 `area` 放得下（`title`＝標題列的高，不算在大小裡）。
fn fitted(size: (i32, i32), area: Frame, title: i32) -> (i32, i32) {
    (
        size.0.min(area.2).max(1),
        size.1.min(area.3.saturating_sub(title)).max(1),
    )
}

/// 大小是 `size` 的視窗開在 `main` 中央的位置；`area`（螢幕可用範圍）放得下時整個都在裡面，放不下時左上角對齊它。
fn centered(main: Frame, size: (i32, i32), area: Option<Frame>) -> (i32, i32) {
    let (mut x, mut y) = (
        main.0 + (main.2 - size.0) / 2,
        main.1 + (main.3 - size.1) / 2,
    );
    if let Some((ax, ay, aw, ah)) = area {
        x = x.min(ax + aw - size.0).max(ax);
        y = y.min(ay + ah - size.1).max(ay);
    }
    (x, y)
}

/// 顯示。PC：開在主視窗中央、登記（[`Hosted::BLOCKS`] 的擋住先開的）；單一視窗時換上畫面、放在疊的最上面（已經在疊裡就移到最上面）。
pub fn show<C: Hosted>(c: &C) -> Result<(), slint::PlatformError> {
    #[cfg(target_os = "android")]
    crate::android::note_keys();
    c.wire_text();
    if !single() {
        let again = opened_before(&c.item_tree());
        // 開過的留在原本的地方；主視窗換了螢幕時跟過去
        #[cfg(windows)]
        let again = again && !kept::follows(kept::key_of::<C>());
        // 先照記住的放；沒記過、或那個螢幕不在了，才照（記住的）大小置中
        #[cfg(windows)]
        if !c.window().is_visible() {
            kept::opened(kept::key_of::<C>());
            let placed = place_kept(c, again, crate::has_native_window(c.window()));
            if !placed.at {
                center(c, again, placed.size);
            }
        }
        #[cfg(not(windows))]
        center(c, again, None);
        // 自己沒有接關閉的（尋找、說明、影響預覽…）：按標題列的 ✕、按 Esc 一樣要先記下大小與位置
        let me = c.item_tree();
        if !CLOSES.with(|v| v.borrow().iter().any(|w| same(w, &me))) {
            on_close(c, || slint::CloseRequestResponse::HideWindow);
        }
        c.show()?;
        register(c);
        // 對話框裡按 Esc＝按標題列的 ✕：等這一輪按鍵做完再關（關閉處理可能把這個視窗整個放掉）
        let weak = c.as_weak();
        c.on_stack_close(Box::new(move || {
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                if let Some(c) = weak.upgrade() {
                    c.window()
                        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
                }
            });
        }));
        return Ok(());
    }
    let adapter = shared()?;
    let inner = WindowInner::from_pub(adapter.window());
    let me = c.item_tree();
    let below = BASE
        .with(|b| b.borrow().as_ref().and_then(ItemTreeWeak::upgrade))
        .or_else(|| inner.try_component());
    let already_top = STACK.with(|s| s.borrow().last().is_some_and(|w| same(w, &me)));
    // 疊上去之後在它下面的那一層：疊裡最上面的（不算自己），沒有疊就是最底下那一層
    let under = STACK
        .with(|s| {
            s.borrow()
                .iter()
                .rev()
                .filter_map(ItemTreeWeak::upgrade)
                .find(|t| !VRc::ptr_eq(t, &me))
        })
        .or_else(|| below.clone().filter(|b| !VRc::ptr_eq(b, &me)));
    // 下面那一層的畫面當底圖（已經在最上面時沿用原本的底圖）。截圖畫的是視窗上現在的內容，
    // 對話框建立時（例如 init 裡設焦點）可能已經把自己換上去了，所以先把下面那一層放回去再截
    let backdrop = if already_top {
        None
    } else {
        if let Some(u) = &under {
            inner.set_component(u);
        }
        adapter
            .window()
            .take_snapshot()
            .ok()
            .map(slint::Image::from_rgba8)
    };
    STACK.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|w| w.upgrade().is_some() && !same(w, &me));
        if s.is_empty()
            && let Some(b) = below.filter(|b| !VRc::ptr_eq(b, &me))
        {
            s.push(VRc::downgrade(&b));
        }
        s.push(VRc::downgrade(&me));
    });
    publish();
    c.touch_sizes();
    // 文字框的焦點：這一層自己報；換層時先當作沒有在打字（下面那一層的文字框焦點不跟著上來）
    layer_changed();
    c.on_typing(Box::new(typing));
    c.on_lift_for(lift);
    c.on_step(Keys {
        step,
        text_key,
        on_combo,
        ok_key,
        pan,
        layer_focused: || ON_LAYER.set(true),
    });
    // 第一次用到時 Slint 才建視窗（同時把它設成內容）；之後的顯示要自己換上去
    let _ = c.window();
    if let Some(backdrop) = backdrop {
        // 先照 PC 填滿量大小，再疊上來
        c.stack_layer(None);
        let (width, height) = preferred_stacked(&me);
        c.stack_layer(Some(Layer {
            backdrop,
            width,
            height,
        }));
        let weak = VRc::downgrade(&me);
        c.on_stack_close(Box::new(move || {
            if let Some(t) = weak.upgrade() {
                close_tree(&t);
            }
        }));
    }
    inner.set_component(&me);
    c.show()?;
    if !C::MAIN {
        focus_first(inner);
    }
    Ok(())
}

/// 換上對話框時 Slint 會把焦點清掉：不給的話，對話框剛打開時沒有元件收按鍵，遙控器與鍵盤都沒有作用。
/// 第一個收得下的是對話框自己的按鍵層（`KDialog` 的 `mnkeys`），不是文字框，所以不會叫出螢幕鍵盤。
fn focus_first(inner: &WindowInner) {
    inner.focus_next_item();
}

/// 關掉。PC：關視窗、被它擋住的恢復；單一視窗時拿出疊，關的是最上面那一個就換回下面那一個。
pub fn hide<C: Hosted>(c: &C) -> Result<(), slint::PlatformError> {
    if !single() {
        #[cfg(windows)]
        if c.window().is_visible() {
            kept::note(kept::key_of::<C>(), c.window());
        }
        let r = c.hide();
        let me = c.item_tree();
        WINDOWS.with(|w| {
            w.borrow_mut()
                .retain(|x| x.tree.upgrade().is_some() && !same(&x.tree, &me));
        });
        apply_blocked();
        return r;
    }
    hide_tree(&c.item_tree())
}

/// 疊著的先收到一旁、露出最底下那一層（例：Studio 開著時打開播放器裡的設定頁）。收著的還算開著（[`is_visible`]），
/// 只是看不到；返回鍵照沒有疊的時候處理。回真＝有收，用完要叫 [`bring_back`]。
pub fn set_aside() -> bool {
    if !single() {
        return false;
    }
    let taken = STACK.with(|s| {
        let mut s = s.borrow_mut();
        let base = s.first().and_then(ItemTreeWeak::upgrade);
        if s.len() <= 1 {
            return None;
        }
        base.map(|b| (b, std::mem::take(&mut *s)))
    });
    let Some((base, all)) = taken else {
        return false;
    };
    ASIDE.with(|a| *a.borrow_mut() = all);
    publish();
    layer_changed();
    put_on(&base).is_ok()
}

/// 把 [`set_aside`] 收起來的放回來。中間又疊了別的時，放在那些的下面。
pub fn bring_back() {
    let mut all = ASIDE.with(|a| std::mem::take(&mut *a.borrow_mut()));
    all.retain(|w| w.upgrade().is_some());
    if all.len() <= 1 {
        return;
    }
    let top = STACK.with(|s| {
        let mut s = s.borrow_mut();
        let over: Vec<ItemTreeWeak> = s.drain(..).skip(1).collect();
        let covered = !over.is_empty();
        *s = all;
        s.extend(over);
        (!covered)
            .then(|| s.last().and_then(ItemTreeWeak::upgrade))
            .flatten()
    });
    publish();
    if let Some(t) = top {
        layer_changed();
        if put_on(&t).is_ok() {
            returned(&t);
        }
    }
}

/// 換回 `next` 那一層之後：叫它登記的事（[`on_return`]、[`on_base_return`]）。
fn returned(next: &ItemTreeRc) {
    let then = RETURN
        .with(|r| {
            let r = r.borrow();
            r.iter().find(|(w, _)| same(w, next)).map(|x| x.1.clone())
        })
        .or_else(|| {
            BASE_RETURN
                .with(|b| b.borrow().clone())
                .filter(|_| !stacked())
        });
    // 借用放掉之後才叫：裡面可能又開別的視窗
    if let Some(f) = then {
        f();
    } else if stacked()
        && let Ok(adapter) = shared()
    {
        // 底下的是另一個對話框：同樣要還它焦點
        focus_first(WindowInner::from_pub(adapter.window()));
    }
}

/// 對話框裡沒有元件用到的方向鍵（電視的遙控器）：換到下一個或上一個欄位，和 Tab 同一條路。
/// 等這一輪的按鍵處理完才送，不在按鍵的回呼裡再送按鍵。
/// 走到對話框的按鍵層時再走一步：那一層看不出焦點在哪裡（剛打開時靠它接按鍵，所以不能設成 Tab 不停）。
fn step(back: bool) {
    use slint::platform::{Key, WindowEvent};
    let layer = LAYER.get();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        let Ok(adapter) = shared() else { return };
        if LAYER.get() != layer {
            return;
        }
        rest();
        let text: slint::SharedString = if back { Key::Backtab } else { Key::Tab }.into();
        let w = adapter.window();
        let go = || {
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
        };
        ON_LAYER.set(false);
        go();
        if ON_LAYER.get() {
            go();
        }
    });
}

/// 把這一層換上視窗。共用視窗的 show：記住現在的內容、重新排版成視窗的大小。
fn put_on(tree: &ItemTreeRc) -> Result<(), slint::PlatformError> {
    let adapter = shared()?;
    WindowInner::from_pub(adapter.window()).set_component(tree);
    adapter.window().show()
}

fn hide_tree(me: &ItemTreeRc) -> Result<(), slint::PlatformError> {
    ASIDE.with(|a| a.borrow_mut().retain(|w| !same(w, me)));
    let (on_top, next) = STACK.with(|s| {
        let mut s = s.borrow_mut();
        let on_top = s.last().is_some_and(|w| same(w, me));
        s.retain(|w| w.upgrade().is_some() && !same(w, me));
        if !on_top {
            return (false, None);
        }
        let next = s.last().and_then(ItemTreeWeak::upgrade);
        if s.len() <= 1 {
            // 只剩最底下那一層：回到「沒有疊」
            s.clear();
        }
        (true, next)
    });
    publish();
    // 關掉的那一層可能正在打字（文字框有焦點）：換回下面那一層時當作沒有在打字。
    // 關的不是最上面那一層時不動：最上面那一層可能正在打字
    if on_top {
        layer_changed();
    }
    let Some(next) = next else {
        return Ok(());
    };
    put_on(&next)?;
    returned(&next);
    Ok(())
}

/// 疊著的全部關掉、換回最底下那一層（Android 的播放器）時叫 `f`：用途同 [`on_return`]。
pub fn on_base_return(f: impl Fn() + 'static) {
    BASE_RETURN.with(|b| *b.borrow_mut() = Some(Rc::new(f)));
}

/// 上面疊著的關掉、換回這一層時叫 `f`（單一視窗才用）。換內容時 Slint 會把鍵盤焦點清掉，不放回去的話，
/// 實體鍵盤與手把要先點一下畫面才有作用；PC 的視窗各有各的焦點，不必。
pub fn on_return<C: Hosted>(c: &C, f: impl Fn() + 'static) {
    let me = c.item_tree();
    RETURN.with(|r| {
        let mut r = r.borrow_mut();
        r.retain(|(w, _)| w.upgrade().is_some() && !same(w, &me));
        r.push((VRc::downgrade(&me), Rc::new(f)));
    });
}

/// 關閉處理（PC 的視窗標題列 ✕）：PC 設在視窗上（上面開著別的對話框時不關、把它帶到前面）；單一視窗時記在這一層，✕ 與返回鍵用。
pub fn on_close<C: Hosted>(c: &C, mut f: impl FnMut() -> slint::CloseRequestResponse + 'static) {
    if !single() {
        let me = c.item_tree();
        CLOSES.with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|w| w.upgrade().is_some() && !same(w, &me));
            v.push(VRc::downgrade(&me));
        });
        let weak = c.as_weak();
        c.window().on_close_requested(move || {
            if weak.upgrade().is_some_and(|c| refused(&c)) {
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            // 關掉之後就問不到位置了：先記
            #[cfg(windows)]
            if let Some(c) = weak.upgrade() {
                kept::note(kept::key_of::<C>(), c.window());
            }
            f()
        });
        return;
    }
    let me = c.item_tree();
    CLOSE.with(|cl| {
        let mut cl = cl.borrow_mut();
        cl.retain(|(w, _)| w.upgrade().is_some() && !same(w, &me));
        cl.push((VRc::downgrade(&me), Box::new(f)));
    });
}

/// 這一層自己的返回鍵處理（單一視窗才用；PC 沒有返回鍵）：[`close_top`] 關完選單之後、關這一層之前先問它，
/// 回真＝處理了（例：Studio 收起開著的原地改字），這一下就不關那一層。
pub fn on_back<C: Hosted>(c: &C, f: impl FnMut() -> bool + 'static) {
    let me = c.item_tree();
    BACK.with(|b| {
        let mut b = b.borrow_mut();
        b.retain(|(w, _)| w.upgrade().is_some() && !same(w, &me));
        b.push((VRc::downgrade(&me), Box::new(f)));
    });
}

/// 問這一層的返回鍵處理（沒有設的＝沒處理）。處理裡可以再顯示、關閉別的層。
fn back_tree(me: &ItemTreeRc) -> bool {
    let taken = BACK.with(|b| {
        let mut b = b.borrow_mut();
        let i = b.iter().position(|(w, _)| same(w, me))?;
        Some(b.remove(i))
    });
    let Some((w, mut f)) = taken else {
        return false;
    };
    let handled = f();
    BACK.with(|b| {
        let mut b = b.borrow_mut();
        if !b.iter().any(|(x, _)| same(x, me)) {
            b.push((w, f));
        }
    });
    handled
}

/// 照這一層的關閉處理關它（沒有設的＝直接關）。處理裡可以再顯示、關閉別的層。
fn close_tree(me: &ItemTreeRc) {
    let taken = CLOSE.with(|cl| {
        let mut cl = cl.borrow_mut();
        let i = cl.iter().position(|(w, _)| same(w, me))?;
        Some(cl.remove(i))
    });
    let response = match taken {
        Some((w, mut f)) => {
            let r = f();
            // 處理裡沒有換一個新的才放回去
            CLOSE.with(|cl| {
                let mut cl = cl.borrow_mut();
                if !cl.iter().any(|(x, _)| same(x, me)) {
                    cl.push((w, f));
                }
            });
            r
        }
        None => slint::CloseRequestResponse::HideWindow,
    };
    if matches!(response, slint::CloseRequestResponse::HideWindow) {
        let _ = hide_tree(me);
    }
}

/// 返回鍵：有開著的選單或下拉先關它；文字框拿著焦點時先送一次 Esc（照 PC 的規則取消那個編輯：
/// Studio 的原地改字、對話框的取消）；再來是疊——照最上面那一層的關閉處理關它。有處理到回傳真；
/// 都沒有回傳假（交給播放器自己處理）。
///
/// 螢幕鍵盤開著時第一下返回鍵由系統收鍵盤、不會到這裡；鍵盤收起後文字框還拿著焦點，第二下不可以就把整個
/// Studio 關掉。送過 Esc 還在打字（沒人接）時，下一下照常關那一層。
pub fn close_top() -> bool {
    if !single() {
        return false;
    }
    // 開著的選單、下拉先關（一次關一層；提示框不算），Android 的慣例
    if close_popup() {
        return true;
    }
    let stacked = STACK.with(|s| s.borrow().len() > 1);
    if stacked
        && typing_now()
        && !ESC_SENT.swap(true, Ordering::AcqRel)
        && let Ok(adapter) = shared()
    {
        let esc: slint::SharedString = slint::platform::Key::Escape.into();
        let w = adapter.window();
        let taken = matches!(
            w.dispatch_event_with_result(slint::platform::WindowEvent::KeyPressed {
                text: esc.clone()
            }),
            Ok(slint::platform::WindowEventDispatchResult::Accepted)
        );
        w.dispatch_event(slint::platform::WindowEvent::KeyReleased { text: esc });
        // 沒有人接（例：原始碼模式、文字面板）：這一下照常往下做，不然看起來像沒反應
        if taken {
            return true;
        }
    }
    let top = STACK.with(|s| {
        let s = s.borrow();
        if s.len() <= 1 {
            None
        } else {
            s.last().and_then(ItemTreeWeak::upgrade)
        }
    });
    let Some(top) = top else {
        return false;
    };
    // 那一層自己先處理（例：Studio 收起開著的原地改字——鍵盤收起之後文字框的焦點狀態會先掉，上面送 Esc 那一條接不到，
    // Android 平板）；沒處理才關它
    if back_tree(&top) {
        return true;
    }
    close_tree(&top);
    true
}

/// 關掉最上面一個彈出的選單或下拉（子選單一層一層關）。提示框不算。有關到才回 true。
fn close_popup() -> bool {
    let Ok(adapter) = shared() else {
        return false;
    };
    let inner = WindowInner::from_pub(adapter.window());
    let id = inner
        .active_popups()
        .iter()
        .rev()
        .find(|p| !matches!(p.window_kind, WindowKind::ToolTip))
        .map(|p| p.popup_id);
    match id {
        Some(id) => {
            inner.close_popup(id);
            true
        }
        None => false,
    }
}

/// 這個視窗上開著選單或下拉（提示框不算）。
pub fn popup_open(win: &slint::Window) -> bool {
    WindowInner::from_pub(win)
        .active_popups()
        .iter()
        .any(|p| !matches!(p.window_kind, WindowKind::ToolTip))
}

/// 開著沒：PC 問視窗；單一視窗時看它在不在疊裡（沒有疊的時候看是不是視窗上的那一個）。
pub fn is_visible<C: Hosted>(c: &C) -> bool {
    if !single() {
        return c.window().is_visible();
    }
    let me = c.item_tree();
    if ASIDE.with(|a| a.borrow().iter().any(|w| same(w, &me))) {
        return true;
    }
    let stacked = STACK.with(|s| {
        let s = s.borrow();
        if s.is_empty() {
            None
        } else {
            Some(s.iter().any(|w| same(w, &me)))
        }
    });
    stacked.unwrap_or_else(|| {
        shared().is_ok_and(|a| {
            WindowInner::from_pub(a.window())
                .try_component()
                .is_some_and(|t| VRc::ptr_eq(&t, &me))
        })
    })
}

/// 視窗現在是使用中的嗎（切到別的程式時不是）。
pub fn active<C: ComponentHandle>(c: &C) -> bool {
    WindowInner::from_pub(c.window()).active()
}

/// 有幾個對話框在等回答（PC 各開各的視窗時只分得出有沒有：0 或 1）。做一件事前後各問一次，變多＝那件事開了對話框。
pub fn waiting<C: Hosted>(c: &C) -> usize {
    if single() {
        depth()
    } else {
        usize::from(blocked(c))
    }
}

/// 疊了幾層（不算最底下那一層）。給測試與記錄用。
pub fn depth() -> usize {
    STACK.with(|s| s.borrow().len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::{
        KeyMods, REST, TV, TYPING, caret_line, centered, layer_changed, lift_to, pan_to, text_key,
    };
    use slint::platform::Key;
    use std::sync::atomic::Ordering;

    /// 方向鍵走到的文字框：第一下確定是叫螢幕鍵盤，之後照平常；直接打字的話 Enter 不被拿走；
    /// 上、下只有方向鍵走過來的（電視上一律）才拿來換欄位；換了一層就都不算數。
    #[test]
    fn keys_on_a_text_field_reached_by_arrows() {
        i_slint_backend_testing::init_no_event_loop();
        let k = |k: Key| slint::SharedString::from(k);
        let press = |t: &str| text_key(t, KeyMods::default());
        let shift = KeyMods {
            shift: true,
            ..KeyMods::default()
        };
        TYPING.store(true, Ordering::Release);
        assert!(!press(&k(Key::Return)), "不是方向鍵走到的");
        assert!(!press(&k(Key::DownArrow)), "數字框的加減、長文字的捲動照舊");
        REST.set(Some(0));
        assert!(press(&k(Key::DownArrow)) && press(&k(Key::UpArrow)));
        assert!(!text_key(&k(Key::DownArrow), shift), "Shift＋下是選取");
        assert!(!press(&k(Key::LeftArrow)), "在字裡移動");
        assert!(press(&k(Key::Return)));
        assert!(!press(&k(Key::Return)), "已經叫出來了");
        REST.set(Some(0));
        assert!(!press("a") && REST.get().is_none(), "實體鍵盤打了字");
        assert!(!press(&k(Key::Return)));
        TV.store(true, Ordering::Release);
        assert!(press(&k(Key::DownArrow)), "電視上一律換欄位");
        TV.store(false, Ordering::Release);
        REST.set(Some(0));
        layer_changed();
        assert!(REST.get().is_none(), "關掉對話框之後，原地改字要叫得出鍵盤");
        REST.set(Some(0));
        assert!(!press(&k(Key::Return)), "不在文字框上");
        REST.set(None);
    }

    #[test]
    fn a_dialog_opens_in_the_middle_of_the_main_window_and_stays_on_the_screen() {
        let screen = Some((0, 0, 1920, 1040));
        assert_eq!(
            centered((100, 100, 1000, 700), (400, 300), screen),
            (400, 300)
        );
        // 主視窗靠邊、或一部分在螢幕外：整個對話框都留在可用範圍裡
        assert_eq!(
            centered((1700, 900, 1000, 700), (400, 300), screen),
            (1520, 740)
        );
        assert_eq!(
            centered((-900, -600, 1000, 700), (400, 300), screen),
            (0, 0)
        );
        // 左邊的螢幕（座標是負的）
        assert_eq!(
            centered(
                (-1800, 50, 1000, 700),
                (400, 300),
                Some((-1920, 0, 1920, 1040))
            ),
            (-1500, 250)
        );
        // 比螢幕大：標題列看得到
        assert_eq!(centered((0, 0, 800, 600), (3000, 2000), screen), (0, 0));
        assert_eq!(centered((0, 0, 800, 600), (200, 100), None), (300, 250));
    }

    /// 被鍵盤蓋住才往上移；看得到就不動；最多移到打字的那一行還在畫面裡
    #[test]
    fn a_field_outside_the_screen_is_brought_in() {
        assert_eq!(pan_to(0.0, 100.0, 140.0, 540.0), 0.0, "看得到");
        assert_eq!(pan_to(0.0, 560.0, 600.0, 540.0), 84.0, "在下面");
        assert_eq!(pan_to(84.0, 476.0, 516.0, 540.0), 84.0, "移好了就不再動");
        assert_eq!(pan_to(184.0, -34.0, 6.0, 540.0), 70.0, "在上面");
        assert_eq!(pan_to(184.0, -34.0, 446.0, 540.0), 114.0, "下緣也要看得到");
        assert_eq!(pan_to(84.0, -74.0, -34.0, 540.0), 0.0, "第一個：回到原位");
        assert_eq!(pan_to(84.0, -34.0, 700.0, 540.0), 84.0, "比畫面高的不動");
    }

    #[test]
    fn typing_field_is_lifted_above_the_keyboard() {
        assert_eq!(lift_to(0.0, 100.0, 120.0, 400.0), 0.0, "看得到");
        assert_eq!(lift_to(0.0, 500.0, 520.0, 400.0), 140.0, "剛好在鍵盤上面");
        assert_eq!(lift_to(140.0, 360.0, 380.0, 400.0), 140.0, "移好了就不再動");
        assert_eq!(
            lift_to(140.0, -40.0, -20.0, 400.0),
            0.0,
            "換到上面的欄位：回原位"
        );
        assert_eq!(
            lift_to(0.0, 90.0, 110.0, 50.0),
            70.0,
            "鍵盤很高：那一行留在畫面裡"
        );
    }

    #[test]
    fn caret_line_in_a_multi_line_field() {
        assert_eq!(caret_line("a\nb\nc", 0, 10.0, 60.0), (10.0, 30.0));
        assert_eq!(caret_line("a\nb\nc", 5, 10.0, 60.0), (50.0, 70.0));
        // 框比文字高：一行不會跟著變高
        assert_eq!(caret_line("a", 1, 10.0, 300.0), (10.0, 38.0));
    }
}
