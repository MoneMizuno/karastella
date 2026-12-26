//! 播放器的焦點：電視遙控器與鍵盤（design/player §6）。
//!
//! - 畫面分成**區塊**（選單列、進度條、控制列、抽屜的分頁列、清單分頁、清單…），上下鍵在區塊之間、左右鍵在區塊裡（到頭停住）；
//!   清單裡上下一列一列走，走到頭才離開清單。進度條拿到焦點時左右＝倒退／前進 5 秒（§6.2）。
//! - 寬畫面的抽屜在右邊（第二欄）：控制列最右一顆再按右＝進抽屜的清單；抽屜裡按左回控制列。窄畫面的抽屜接在控制列下面。
//! - 每個可以按的元件在 Slint 端知道自己是第幾區第幾顆（`Player.focus-block`、`focus-i`），拿到焦點時畫框；按「確定」時
//!   由那個元件自己執行它的點擊（`Player.act-n` 加一），不在 Rust 重寫一份動作。長按確定＝它的長按（`hold-n`）。
//! - 焦點只在按過方向鍵、確定之後畫（`keys-shown`）；摸了螢幕就收。
//!
//! 這裡只放純邏輯（單元測試直接測）；讀寫 Slint 的全域在 [`handle`]。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

thread_local! {
    /// 下一個鍵是觸控轉來的（歌詞區的點一下、左右滑＝空白鍵、← →）：焦點不接、框收起來
    static FROM_TOUCH: Cell<bool> = const { Cell::new(false) };
    /// 下一個鍵是程式自己送的（`Player.seek`＝倒退／前進 5 秒，借用 ← → 的處理）：焦點不接、框不動
    static FROM_CODE: Cell<bool> = const { Cell::new(false) };
    /// 上一輪畫面的焦點（框收著時是空的）：換歌、從編輯器回來時畫面重建，框接著剛才的位置
    static LAST: RefCell<Option<Focus>> = const { RefCell::new(None) };
}

/// 程式自己送 ← → 時包住（`player_ui` 的 `on_seek`；控制列的 ⏪⏩、選單的「倒退／前進 5 秒」）。
/// 不標的話，遙控器按確定時這個鍵會被當成「往右移」，觸控時會被當成「先亮框」。
/// 送完就清掉：沒被讀到（例如打點畫面開著）時不會放行下一個真的按鍵。
pub fn from_code(send: impl FnOnce()) {
    FROM_CODE.with(|t| t.set(true));
    send();
    FROM_CODE.with(|t| t.set(false));
}

/// 觸控轉成按鍵之前呼叫（`android::wire_touch`）。
pub fn mark_touch() {
    FROM_TOUCH.with(|t| t.set(true));
}

/// 區塊的編號（Slint 端用同一組數字，`ui/player.slint` 的 `focus-block`）。
pub mod id {
    pub const MENU: i32 = 1;
    pub const SEEK: i32 = 2;
    pub const CTL: i32 = 3;
    pub const SIDE_HEAD: i32 = 4;
    pub const LISTS: i32 = 5;
    pub const ROWS: i32 = 6;
    pub const B_TOP: i32 = 7;
    pub const B_ROUTES: i32 = 8;
    pub const B_FILTERS: i32 = 9;
    pub const B_ROWS: i32 = 10;
    pub const B_BOTTOM: i32 = 11;
    pub const SHEET: i32 = 12;
    pub const MENU_POP: i32 = 13;
    /// 授權說明卡的兩顆按鈕（android-flows §4.2）
    pub const PERM: i32 = 14;
    /// 「自訂要列的欄位」卡片：左欄、右欄、下面的兩顆按鈕
    pub const FIELDS_A: i32 = 15;
    pub const FIELDS_B: i32 = 16;
    pub const FIELDS_BTN: i32 = 17;
    /// 「資訊」分頁：基本～自訂、逐列的內容、「選欄位…」
    pub const INFO_LEVEL: i32 = 18;
    pub const INFO_ROWS: i32 = 19;
    pub const INFO_PICK: i32 = 20;
    /// 清單多選時底下的兩排：全選、取消；加到清單、移除
    pub const SELECT: i32 = 21;
    pub const SELECT_DO: i32 = 22;
    /// 清單上面的「排序…」
    pub const LIST_SORT: i32 = 23;
}

/// 暫時蓋在上面的東西（選單、卡片）：關掉之後，框回到打開它之前的那一格。
fn passing(id: i32) -> bool {
    matches!(
        id,
        id::SHEET | id::MENU_POP | id::PERM | id::FIELDS_A | id::FIELDS_B | id::FIELDS_BTN
    )
}

/// 多選的動作列：結束多選時不見，框回到清單的那一列。
fn selecting(id: i32) -> bool {
    matches!(id, id::SELECT | id::SELECT_DO)
}

/// 選歌畫面的區塊。
fn browsing(id: i32) -> bool {
    (id::B_TOP..=id::B_BOTTOM).contains(&id)
}

/// 控制列的每一顆（固定的編號；看不到或停用的跳過）。
pub mod ctl {
    pub const PREV: usize = 0;
    pub const REW: usize = 1;
    pub const PLAY: usize = 2;
    pub const FWD: usize = 3;
    pub const NEXT: usize = 4;
    pub const REPEAT: usize = 5;
    pub const SHUFFLE: usize = 6;
    pub const SPEED: usize = 7;
    pub const LIST: usize = 8;
    pub const TAP: usize = 9;
    pub const EDIT: usize = 10;
    pub const COUNT: usize = 11;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 一排（左右走）
    Row,
    /// 一欄（上下走）
    List,
    /// 進度條（左右＝倒退／前進）
    Seek,
}

/// 一個區塊：編號、在哪一欄（0＝主欄、1＝右邊的抽屜）、種類、每一項能不能拿焦點。
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: i32,
    pub col: u8,
    pub kind: Kind,
    pub on: Vec<bool>,
}

impl Block {
    fn new(id: i32, col: u8, kind: Kind, on: Vec<bool>) -> Block {
        Block { id, col, kind, on }
    }
    fn any(&self) -> bool {
        self.on.iter().any(|x| *x)
    }
    fn first(&self) -> Option<usize> {
        self.on.iter().position(|x| *x)
    }
    fn last(&self) -> Option<usize> {
        self.on.iter().rposition(|x| *x)
    }
    /// 從 i 往 dir 找下一個能拿焦點的（不含 i）。
    fn next_from(&self, i: usize, dir: i32) -> Option<usize> {
        let mut j = i as i64;
        loop {
            j += i64::from(dir);
            let k = usize::try_from(j).ok()?;
            if *self.on.get(k)? {
                return Some(k);
            }
        }
    }
    /// 離 i 最近、能拿焦點的那一項（i 本身可以就回 i）。
    fn nearest(&self, i: usize) -> Option<usize> {
        // 清單一次少了很多項：從最後一項找起
        let i = i.min(self.on.len().checked_sub(1)?);
        if self.on.get(i).copied().unwrap_or(false) {
            return Some(i);
        }
        (1..self.on.len()).find_map(|d| {
            [i.checked_sub(d), Some(i + d)]
                .into_iter()
                .flatten()
                .find(|k| self.on.get(*k).copied().unwrap_or(false))
        })
    }
}

/// 畫面現在的樣子（從 Slint 的全域讀；單元測試直接造）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    pub wide: bool,
    pub queue_open: bool,
    /// 有一層蓋著、鍵要交給它自己（輸入框、設定頁）
    pub modal: bool,
    pub sheet_open: bool,
    /// 選單卡的每一項（"—" 是分隔線）
    pub sheet: Vec<String>,
    pub menu_shown: bool,
    pub menu_index: i32,
    pub queue_len: usize,
    pub can_edit: bool,
    /// 選單「說明」有沒有「授權與第三方聲明」
    pub can_licenses: bool,
    /// 選單「歌詞」有沒有「顯示與這首的設定…」「微調的說明…」
    pub can_display: bool,
    /// 編輯其他 App 播放的歌詞…（有編輯器時；一定和 `can_display` 一起有）
    pub can_edit_other: bool,
    pub info_ready: bool,
    /// 「資訊」分頁開著（清單不在畫面上）
    pub info_tab: bool,
    pub lists_ready: bool,
    pub next_ready: bool,
    pub list_ops_ready: bool,
    pub lists: usize,
    pub browse_open: bool,
    pub browse_can_up: bool,
    pub browse_len: usize,
    /// 選歌清單選了一首（底下「加到播放清單」「播放」才能按）
    pub browse_selected: bool,
    /// 選歌清單是空的、中間有一顆按鈕（打開設定或清除搜尋）：遙控器要走得到（不然電視上是死路）
    pub browse_empty_action: bool,
    /// 選歌的來源有幾個（來源一列；android-flows §4.1）
    pub sources: usize,
    /// 授權說明卡開著
    pub perm_open: bool,
    /// 「自訂要列的欄位」開著：兩欄的每一列是不是欄位（分區的標題不是）
    pub fields: Option<(Vec<bool>, Vec<bool>)>,
    /// 清單多選中
    pub selecting: bool,
    /// 手機橫向：換清單與排序那兩排收起來了
    pub short: bool,
    /// 「資訊」分頁的每一列停不停（分區的標題不停）、是不是「自訂」（多一顆「選欄位…」）
    pub info_rows: Vec<bool>,
    pub info_custom: bool,
}

/// 彈出選單每一份的項目數與能不能按（和 `ui/player.slint` 的 `menu` 同一個順序）。
fn menu_items(s: &Snap) -> Vec<bool> {
    match s.menu_index {
        0 => vec![true, true, s.queue_len > 0, true, true],
        1 => vec![true; 7],
        // 改選歌詞…、時間微調…、打點、在 Studio 編輯、浮動歌詞；顯示與這首的設定…、微調的說明…、編輯其他 App 播放的歌詞…（有才算）
        2 => {
            let mut v = vec![true, true, true, s.can_edit, true];
            v.extend([true; 2].into_iter().filter(|_| s.can_display));
            v.extend([true].into_iter().filter(|_| s.can_edit_other));
            v
        }
        // 關於、授權與第三方聲明（有才算）
        3 => vec![true; 1 + usize::from(s.can_licenses)],
        _ => Vec::new(),
    }
}

/// 照畫面組出區塊（由上往下；抽屜在第二欄時 col＝1）。蓋著一層、鍵要交給它時回空的。
#[must_use]
pub fn blocks(s: &Snap) -> Vec<Block> {
    use Kind::{List, Row, Seek};
    if s.modal {
        return Vec::new();
    }
    // 授權說明卡蓋在上面：遙控器只走卡上的兩顆（底下的選歌不接）
    if s.perm_open {
        return vec![Block::new(id::PERM, 0, Row, vec![true; 2])];
    }
    if let Some((a, b)) = &s.fields {
        return vec![
            Block::new(id::FIELDS_A, 0, List, a.clone()),
            Block::new(id::FIELDS_B, 1, List, b.clone()),
            Block::new(id::FIELDS_BTN, 0, Row, vec![true; 2]),
        ];
    }
    if s.sheet_open {
        return vec![Block::new(
            id::SHEET,
            0,
            List,
            s.sheet.iter().map(|t| t != "—").collect(),
        )];
    }
    if s.menu_shown {
        return vec![Block::new(id::MENU_POP, 0, List, menu_items(s))];
    }
    if s.browse_open {
        let mut v = vec![Block::new(id::B_TOP, 0, Row, vec![s.browse_can_up, true])];
        if s.next_ready || s.lists_ready {
            // 最後一格是搜尋框
            v.push(Block::new(id::B_ROUTES, 0, Row, vec![true; s.sources + 1]));
        }
        v.push(Block::new(id::B_FILTERS, 0, Row, vec![true; 4]));
        // 空清單時那顆按鈕當成清單的第 0 項（Slint 端 fb 10、fi 0）
        let rows = if s.browse_len == 0 && s.browse_empty_action {
            1
        } else {
            s.browse_len
        };
        v.push(Block::new(id::B_ROWS, 0, List, vec![true; rows]));
        v.push(Block::new(
            id::B_BOTTOM,
            0,
            Row,
            vec![s.browse_selected, s.browse_selected],
        ));
        v.retain(Block::any);
        return v;
    }
    // 多選中：只在清單與底下的動作列之間走（返回＝結束多選）；清單收起來、切到「資訊」時看不見，照平常的走
    if s.selecting && s.queue_open && !s.info_tab {
        let mut v = vec![
            Block::new(id::ROWS, 0, List, vec![true; s.queue_len]),
            Block::new(id::SELECT, 0, Row, vec![true; 2]),
            Block::new(id::SELECT_DO, 0, Row, vec![true; 2]),
        ];
        v.retain(Block::any);
        return v;
    }
    let mut c = vec![false; ctl::COUNT];
    for k in [
        ctl::PREV,
        ctl::REW,
        ctl::PLAY,
        ctl::FWD,
        ctl::NEXT,
        ctl::REPEAT,
        ctl::SPEED,
        ctl::LIST,
        ctl::TAP,
    ] {
        c[k] = true;
    }
    c[ctl::SHUFFLE] = s.lists_ready || s.list_ops_ready;
    c[ctl::EDIT] = s.can_edit;
    let mut v = vec![
        Block::new(id::MENU, 0, Row, vec![true; 4]),
        Block::new(id::SEEK, 0, Seek, vec![true]),
        Block::new(id::CTL, 0, Row, c),
    ];
    if s.queue_open {
        let col = u8::from(s.wide);
        v.push(Block::new(
            id::SIDE_HEAD,
            col,
            Row,
            vec![s.info_ready, s.info_ready, true],
        ));
        if s.info_tab {
            v.push(Block::new(id::INFO_LEVEL, col, Row, vec![true; 4]));
            v.push(Block::new(id::INFO_ROWS, col, List, s.info_rows.clone()));
            if s.info_custom {
                v.push(Block::new(id::INFO_PICK, col, Row, vec![true]));
            }
        } else {
            if (s.next_ready || s.lists_ready) && !s.short {
                let mut l = vec![true; s.lists];
                l.push(true);
                v.push(Block::new(id::LISTS, col, Row, l));
            }
            if s.list_ops_ready && !s.short {
                v.push(Block::new(id::LIST_SORT, col, Row, vec![true]));
            }
            v.push(Block::new(id::ROWS, col, List, vec![true; s.queue_len]));
        }
    }
    v.retain(Block::any);
    v
}

/// 按了什麼（方向鍵、確定、長按確定）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Hold,
}

/// 結果：焦點移到哪、要按下哪一個、倒退／前進。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// 焦點在（區塊, 第幾項）——包括「第一次按，只把框畫出來」
    Move(i32, usize),
    /// 按下拿到焦點的那一個
    Act,
    /// 長按拿到焦點的那一個
    Hold,
    /// 進度條上的左右：false＝倒退
    Seek(bool),
    /// 沒有東西可以給焦點（鍵交回去）
    Pass,
}

/// 焦點的狀態：目前在哪、每個區塊上次停在哪。
#[derive(Clone, Debug, Default)]
pub struct Focus {
    pub at: Option<(i32, usize)>,
    memory: HashMap<i32, usize>,
    /// 播放器、選歌各自最後停在哪（蓋在上面的關掉後回去）
    under: [Option<(i32, usize)>; 2],
}

impl Focus {
    /// 一開始的焦點：選單卡、彈出選單在第一項；選歌在清單（沒有就最上面）；播放器在播放／暫停。
    fn home(&self, bs: &[Block]) -> Option<(i32, usize)> {
        let pick = |id: i32| bs.iter().find(|b| b.id == id);
        for want in [id::SHEET, id::MENU_POP, id::B_ROWS, id::CTL] {
            if let Some(b) = pick(want) {
                // 這一塊沒有能拿焦點的（例如空的選歌清單）：換下一個，不是整個放棄
                let i = self
                    .memory
                    .get(&want)
                    .and_then(|i| b.nearest(*i))
                    .or_else(|| {
                        if want == id::CTL {
                            b.nearest(ctl::PLAY)
                        } else {
                            b.first()
                        }
                    });
                if let Some(i) = i {
                    return Some((want, i));
                }
            }
        }
        bs.first().and_then(|b| b.first().map(|i| (b.id, i)))
    }

    fn set(&mut self, at: (i32, usize)) -> Out {
        self.at = Some(at);
        self.memory.insert(at.0, at.1);
        if !passing(at.0) && !selecting(at.0) {
            self.under[usize::from(browsing(at.0))] = Some(at);
        }
        Out::Move(at.0, at.1)
    }

    /// 畫面重建之後接著用：蓋在上面的（選單、卡片）與選歌都已經關了，回到播放器最後停的那一格。
    fn resumed(mut self) -> Option<Focus> {
        self.at = self.under[0];
        self.at.is_some().then_some(self)
    }

    /// 進到一個區塊：記得的位置，沒有時照方向（從上面進清單＝第一項、從下面進＝最後一項；一排＝最近的）。
    fn enter(&mut self, b: &Block, from_above: bool, near: Option<usize>) -> Out {
        let i = self
            .memory
            .get(&b.id)
            .and_then(|i| b.nearest(*i))
            // 「第幾顆」只在一排到另一排時沿用（進清單照方向從頭或尾）
            .or_else(|| {
                near.filter(|_| b.kind == Kind::Row)
                    .and_then(|n| b.nearest(n))
            })
            .or_else(|| match (b.kind, b.id) {
                (_, id::CTL) => b.nearest(ctl::PLAY),
                (Kind::List, _) if !from_above => b.last(),
                _ => b.first(),
            });
        match i {
            Some(i) => self.set((b.id, i)),
            None => Out::Pass,
        }
    }

    /// 處理一個鍵。`shown`＝框現在畫著沒有：沒畫著時方向鍵只把框畫出來、不移動。
    pub fn step(&mut self, bs: &[Block], key: Key, shown: bool) -> Out {
        if bs.is_empty() {
            return Out::Pass;
        }
        // 目前的位置還在畫面上嗎（畫面換了：抽屜收起、選單卡關掉…）
        let cur = self.at.and_then(|(bid, i)| {
            let k = bs.iter().position(|b| b.id == bid)?;
            let i = bs[k].nearest(i)?;
            Some((k, i))
        });
        let Some((k, i)) = cur.filter(|_| shown) else {
            // 框畫著、那一格不見了＝蓋在上面的關掉了：回到打開它之前的地方
            let back = self.under[usize::from(bs.iter().any(|b| browsing(b.id)))]
                .filter(|_| shown && !bs.iter().any(|b| passing(b.id)))
                .and_then(|(id, i)| {
                    let b = bs.iter().find(|b| b.id == id)?;
                    b.nearest(i).map(|i| (id, i))
                });
            return match back.or_else(|| self.home(bs)) {
                Some(at) => self.set(at),
                None => Out::Pass,
            };
        };
        self.at = Some((bs[k].id, i));
        let b = &bs[k];
        match key {
            Key::Ok => return Out::Act,
            Key::Hold => return Out::Hold,
            _ => {}
        }
        // 選欄位的兩欄：左右換欄（停在差不多高的那一列），從哪一欄往下都到按鈕
        if matches!(b.id, id::FIELDS_A | id::FIELDS_B) {
            let to = match key {
                Key::Left => Some(id::FIELDS_A),
                Key::Right => Some(id::FIELDS_B),
                Key::Down if b.next_from(i, 1).is_none() => Some(id::FIELDS_BTN),
                _ => None,
            };
            if let Some(to) = to {
                let Some(n) = bs.iter().find(|x| x.id == to && x.id != b.id) else {
                    return Out::Move(b.id, i);
                };
                // 按鈕那一排停在「完成」
                let want = if to == id::FIELDS_BTN { 1 } else { i };
                return n.nearest(want).map_or(Out::Pass, |j| self.set((to, j)));
            }
        }
        // 同一欄的上一個／下一個區塊
        let neighbor = |dir: i32| -> Option<&Block> {
            let col = b.col;
            if dir < 0 {
                bs[..k].iter().rev().find(|x| x.col == col)
            } else {
                bs[k + 1..].iter().find(|x| x.col == col)
            }
        };
        match (b.kind, key) {
            (Kind::Seek, Key::Left) => Out::Seek(false),
            (Kind::Seek, Key::Right) => Out::Seek(true),
            (Kind::List, Key::Up | Key::Down) => {
                let dir = if key == Key::Up { -1 } else { 1 };
                match b.next_from(i, dir) {
                    Some(j) => self.set((b.id, j)),
                    None => match neighbor(dir) {
                        Some(n) => {
                            let n = n.clone();
                            self.enter(&n, dir > 0, None)
                        }
                        None => Out::Move(b.id, i),
                    },
                }
            }
            (_, Key::Up | Key::Down) => {
                let dir = if key == Key::Up { -1 } else { 1 };
                match neighbor(dir) {
                    Some(n) => {
                        let n = n.clone();
                        self.enter(&n, dir > 0, Some(i))
                    }
                    None => Out::Move(b.id, i),
                }
            }
            (Kind::Row, Key::Left | Key::Right) => {
                let dir = if key == Key::Left { -1 } else { 1 };
                if let Some(j) = b.next_from(i, dir) {
                    return self.set((b.id, j));
                }
                self.across(bs, b.col, dir).unwrap_or(Out::Move(b.id, i))
            }
            (Kind::List, Key::Left | Key::Right) => {
                let dir = if key == Key::Left { -1 } else { 1 };
                self.across(bs, b.col, dir).unwrap_or(Out::Move(b.id, i))
            }
            _ => Out::Move(b.id, i),
        }
    }

    /// 欄與欄之間：主欄往右＝進抽屜的清單（沒有清單就抽屜最上面）；抽屜往左＝回控制列。
    fn across(&mut self, bs: &[Block], col: u8, dir: i32) -> Option<Out> {
        match (col, dir) {
            (0, 1) => {
                let side: Vec<&Block> = bs.iter().filter(|b| b.col == 1).collect();
                let target = side
                    .iter()
                    .find(|b| b.id == id::ROWS)
                    .or_else(|| side.first())?;
                let t = (*target).clone();
                Some(self.enter(&t, true, None))
            }
            (1, -1) => {
                let c = bs.iter().find(|b| b.id == id::CTL)?.clone();
                Some(self.enter(&c, true, None))
            }
            _ => None,
        }
    }
}

/// 長按確定的判斷：按下先不動作，系統開始送重複（按住約 0.5 秒）＝長按；沒重複就放開＝按一下（電視的慣例：放開才算）。
#[derive(Clone, Copy, Debug, Default)]
pub struct OkPress {
    pending: bool,
}

impl OkPress {
    /// 按下或重複：回 Some(Hold) 表示這下算長按。
    pub fn down(&mut self, repeat: bool) -> Option<Key> {
        if !repeat {
            self.pending = true;
            return None;
        }
        if self.pending {
            self.pending = false;
            return Some(Key::Hold);
        }
        None
    }
    /// 放開：還在等的話算按一下。
    pub fn up(&mut self) -> Option<Key> {
        if std::mem::take(&mut self.pending) {
            Some(Key::Ok)
        } else {
            None
        }
    }
}

/// 畫面留邊開不開（`[player] safe_area`：auto＝照裝置、on、off；design/player §6.4）。
#[must_use]
pub fn safe_area(layer: Option<&karastella_core::settings::Layer>, is_tv: bool) -> bool {
    use karastella_core::settings::Value;
    // 鍵可能單獨存，也可能整個 [player] 表存成一個值（和 tablet_settings::lookup 同樣兩種都認）
    let v = layer.and_then(|l| {
        l.get(&["player", "safe_area"])
            .cloned()
            .or_else(|| match l.get(&["player"]) {
                Some(Value::Table(t)) => t.get("safe_area").cloned(),
                _ => None,
            })
    });
    match v {
        Some(Value::Str(s)) if s == "on" => true,
        Some(Value::Str(s)) if s == "off" => false,
        _ => is_tv,
    }
}

/// 留邊的大小（Android TV 的慣例：左右 48、上下 27 dp）套到播放器上。
pub fn apply_safe_area(ui: &crate::LyricsView, on: bool) {
    use slint::ComponentHandle;
    let g = ui.global::<crate::Player>();
    g.set_safe_x(if on { 48.0 } else { 0.0 });
    g.set_safe_y(if on { 27.0 } else { 0.0 });
}

/// 從 Slint 的全域讀畫面現在的樣子。
#[must_use]
pub fn snap(ui: &crate::LyricsView) -> Snap {
    use slint::{ComponentHandle, Model};
    let g = ui.global::<crate::Player>();
    // 平板的設定頁蓋著（lyrics.slint 的 settings-mode）
    let settings = ui.get_settings_mode();
    Snap {
        wide: g.get_wide(),
        queue_open: g.get_queue_open(),
        modal: settings || g.get_prompt_open(),
        sheet_open: g.get_sheet_open(),
        sheet: g.get_sheet().iter().map(|s| s.to_string()).collect(),
        menu_shown: g.get_menu_shown(),
        menu_index: g.get_menu_index(),
        queue_len: g.get_queue().row_count(),
        can_edit: g.get_can_edit(),
        can_licenses: g.get_can_licenses(),
        can_display: g.get_can_display(),
        can_edit_other: g.get_can_edit_other(),
        info_ready: g.get_info_ready(),
        info_tab: g.get_info_ready() && g.get_side_tab() == 1,
        lists_ready: g.get_lists_ready(),
        next_ready: g.get_next_ready(),
        list_ops_ready: g.get_list_ops_ready(),
        lists: g.get_lists().row_count(),
        browse_open: g.get_browse_open(),
        browse_can_up: g.get_browse_can_up(),
        browse_len: g.get_browse().row_count(),
        browse_selected: g.get_browse_selected() >= 0,
        browse_empty_action: !g.get_browse_empty_action().is_empty(),
        sources: g.get_sources().row_count(),
        perm_open: g.get_perm_open(),
        fields: g.get_fields_open().then(|| {
            let on = |m: slint::ModelRc<crate::PField>| {
                m.iter().map(|f| !f.label.is_empty()).collect::<Vec<_>>()
            };
            (on(g.get_fields_a()), on(g.get_fields_b()))
        }),
        selecting: g.get_selecting(),
        short: g.get_short(),
        info_rows: g.get_info().iter().map(|r| !r.label.is_empty()).collect(),
        info_custom: g.get_info_level() == 3,
    }
}

/// 這一輪畫面結束時：框收著（手指碰過畫面）就不留位置，下一輪不會自己亮框。
pub fn leave(ui: &crate::LyricsView) {
    use slint::ComponentHandle;
    if !ui.global::<crate::Player>().get_keys_shown() {
        LAST.with(|l| l.borrow_mut().take());
    }
}

/// 新的一輪畫面接好時：接著上一輪的焦點，框也畫回去（上一輪框收著的就從頭開始）。
#[must_use]
pub fn resume(ui: &crate::LyricsView) -> Focus {
    use slint::ComponentHandle;
    let Some(f) = LAST.with(|l| l.borrow().clone()).and_then(Focus::resumed) else {
        return Focus::default();
    };
    if let Some((b, i)) = f.at {
        let g = ui.global::<crate::Player>();
        g.set_focus_block(b);
        g.set_focus_i(i32::try_from(i).unwrap_or(0));
        g.set_keys_shown(true);
    }
    f
}

/// 沒有長按選單的地方，長按確定要不要打開選單列：選單列在畫面上才要（卡片、選歌蓋著時不在上面再開一份）。
fn hold_opens_menu(bs: &[Block]) -> bool {
    bs.iter().any(|b| b.id == id::MENU)
}

/// 播放器開著時的一個鍵（`demo.rs` 的按鍵處理先問這裡）。回 true＝吃掉了。
/// `text` 是 Slint 的鍵（方向鍵、Return、Menu）；`up`＝放開（只有確定鍵用得到）。
pub fn handle(
    ui: &crate::LyricsView,
    focus: &mut Focus,
    ok: &mut OkPress,
    text: &str,
    repeat: bool,
    up: bool,
) -> bool {
    use slint::ComponentHandle;
    use slint::platform::Key as K;
    let g = ui.global::<crate::Player>();
    if FROM_CODE.with(|t| t.replace(false)) {
        return false;
    }
    if FROM_TOUCH.with(|t| t.replace(false)) {
        g.set_keys_shown(false);
        LAST.with(|l| l.borrow_mut().take());
        return false;
    }
    if !g.get_on() {
        return false;
    }
    let is = |k: K| text == slint::SharedString::from(k).as_str();
    let key = if is(K::UpArrow) {
        Some(Key::Up)
    } else if is(K::DownArrow) {
        Some(Key::Down)
    } else if is(K::LeftArrow) {
        Some(Key::Left)
    } else if is(K::RightArrow) {
        Some(Key::Right)
    } else if is(K::Return) {
        if up { ok.up() } else { ok.down(repeat) }
    } else if is(K::Menu) {
        if up || repeat { None } else { Some(Key::Hold) }
    } else {
        return false;
    };
    if up && !is(K::Return) {
        return false;
    }
    let bs = blocks(&snap(ui));
    if bs.is_empty() {
        return false;
    }
    let Some(key) = key else {
        // 確定鍵按下（還不知道是不是長按）：先吃掉
        return true;
    };
    let shown = g.get_keys_shown();
    // 畫面那邊自己挪了框（遙控器開選單＝第一項、選單關掉＝回選單列）：照它的位置接著走
    let (gb, gi) = (g.get_focus_block(), g.get_focus_i());
    if shown && focus.at.map(|a| a.0) != Some(gb) && bs.iter().any(|b| b.id == gb) {
        focus.at = Some((gb, usize::try_from(gi).unwrap_or(0)));
    }
    let out = focus.step(&bs, key, shown);
    LAST.with(|l| *l.borrow_mut() = Some(focus.clone()));
    // 清單變短，停的那一格被夾回範圍裡：畫面的框先跟上，按下的才是它
    if matches!(out, Out::Act | Out::Hold)
        && let Some((b, i)) = focus.at
    {
        g.set_focus_block(b);
        g.set_focus_i(i32::try_from(i).unwrap_or(0));
    }
    match out {
        Out::Move(b, i) => {
            g.set_focus_block(b);
            g.set_focus_i(i32::try_from(i).unwrap_or(0));
            g.set_keys_shown(true);
        }
        Out::Act => g.set_act_n(g.get_act_n() + 1),
        Out::Hold => {
            // 沒有長按選單的地方：打開選單列的第一份（§6.3）
            let has_hold = matches!(g.get_focus_block(), id::ROWS | id::LISTS | id::B_ROWS);
            if has_hold {
                g.set_hold_n(g.get_hold_n() + 1);
            } else if hold_opens_menu(&bs) {
                focus.at = Some((id::MENU, 0));
                g.set_focus_block(id::MENU);
                g.set_focus_i(0);
                g.set_keys_shown(true);
                g.set_act_n(g.get_act_n() + 1);
            }
        }
        // 進度列的左右：交回呼叫端原本的「←／→ 跳 5 秒」。這裡在按鍵回呼裡面，
        // 再經 `seek` 送方向鍵回來會重入同一個回呼，Slint 會直接略過（實際不會跳）
        Out::Seek(_) => return false,
        Out::Pass => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 說明選單：有附授權清單的建置多一項，遙控器走得到
    #[test]
    fn help_menu_has_the_licenses_item_only_when_available() {
        let mut s = Snap {
            menu_index: 3,
            ..Snap::default()
        };
        assert_eq!(menu_items(&s).len(), 1);
        s.can_licenses = true;
        assert_eq!(menu_items(&s), vec![true, true]);
    }

    /// 歌詞選單：手機版多兩項（顯示與這首的設定…、微調的說明…），有編輯器時再多一項（編輯其他 App 播放的歌詞…），遙控器走得到
    #[test]
    fn lyrics_menu_has_the_display_items_only_when_available() {
        let mut s = Snap {
            menu_index: 2,
            can_edit: true,
            ..Snap::default()
        };
        assert_eq!(menu_items(&s).len(), 5);
        s.can_display = true;
        assert_eq!(menu_items(&s), vec![true; 7]);
        s.can_edit_other = true;
        assert_eq!(menu_items(&s), vec![true; 8]);
    }

    fn tv() -> Snap {
        Snap {
            wide: true,
            queue_open: true,
            queue_len: 4,
            info_ready: true,
            ..Snap::default()
        }
    }

    #[test]
    fn first_key_only_shows_the_frame_at_play() {
        let bs = blocks(&tv());
        let mut f = Focus::default();
        assert_eq!(
            f.step(&bs, Key::Right, false),
            Out::Move(id::CTL, ctl::PLAY)
        );
        // 畫著之後才真的走
        assert_eq!(f.step(&bs, Key::Right, true), Out::Move(id::CTL, ctl::FWD));
        // 編輯停用（沒有 can_edit）、隨機看不到：往右走到「打點」為止
        for _ in 0..10 {
            f.step(&bs, Key::Left, true);
        }
        assert_eq!(f.at, Some((id::CTL, ctl::PREV)));
    }

    #[test]
    fn blocks_move_up_and_down_and_the_seek_bar_seeks() {
        let bs = blocks(&tv());
        let mut f = Focus::default();
        f.step(&bs, Key::Up, false);
        assert_eq!(f.step(&bs, Key::Up, true), Out::Move(id::SEEK, 0));
        assert_eq!(f.step(&bs, Key::Left, true), Out::Seek(false));
        assert_eq!(f.step(&bs, Key::Right, true), Out::Seek(true));
        assert_eq!(f.step(&bs, Key::Up, true), Out::Move(id::MENU, 0));
        // 回控制列：記得剛才在播放／暫停
        f.step(&bs, Key::Down, true);
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::CTL, ctl::PLAY));
    }

    #[test]
    fn right_edge_enters_the_drawer_and_left_comes_back() {
        let bs = blocks(&tv());
        let mut f = Focus::default();
        f.step(&bs, Key::Right, false);
        let mut out = Out::Pass;
        for _ in 0..12 {
            out = f.step(&bs, Key::Right, true);
        }
        assert_eq!(out, Out::Move(id::ROWS, 0));
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::ROWS, 1));
        // 清單最上面再按上＝抽屜的分頁列
        f.step(&bs, Key::Up, true);
        assert_eq!(f.step(&bs, Key::Up, true), Out::Move(id::SIDE_HEAD, 0));
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::ROWS, 0));
        // 左＝回控制列（剛才停的「打點」）
        assert_eq!(f.step(&bs, Key::Left, true), Out::Move(id::CTL, ctl::TAP));
        assert_eq!(f.step(&bs, Key::Ok, true), Out::Act);
    }

    #[test]
    fn narrow_drawer_hangs_below_the_controls() {
        let s = Snap {
            wide: false,
            ..tv()
        };
        let bs = blocks(&s);
        assert!(bs.iter().all(|b| b.col == 0));
        let mut f = Focus::default();
        f.step(&bs, Key::Down, false);
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::SIDE_HEAD, 2));
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::ROWS, 0));
    }

    #[test]
    fn empty_browse_starts_on_its_button_or_close() {
        let mut f = Focus::default();
        let with_button = Snap {
            browse_open: true,
            browse_empty_action: true,
            ..tv()
        };
        assert_eq!(
            f.step(&blocks(&with_button), Key::Down, false),
            Out::Move(id::B_ROWS, 0)
        );
        let mut f = Focus::default();
        let bare = Snap {
            browse_open: true,
            ..tv()
        };
        let bs = blocks(&bare);
        assert!(
            bs.iter()
                .all(|b| b.id != id::B_ROWS && b.id != id::B_BOTTOM)
        );
        assert_eq!(f.step(&bs, Key::Down, false), Out::Move(id::B_TOP, 1));
    }

    #[test]
    fn the_field_card_moves_by_column_and_ends_at_done() {
        let s = Snap {
            fields: Some((
                vec![false, true, true, true],
                vec![false, true, false, true, true, true],
            )),
            ..tv()
        };
        let bs = blocks(&s);
        let mut f = Focus::default();
        assert_eq!(f.step(&bs, Key::Down, false), Out::Move(id::FIELDS_A, 1));
        assert_eq!(f.step(&bs, Key::Left, true), Out::Move(id::FIELDS_A, 1));
        f.step(&bs, Key::Down, true);
        // 右欄同一高度是分區的標題：停在旁邊的那一列
        assert_eq!(f.step(&bs, Key::Right, true), Out::Move(id::FIELDS_B, 1));
        for want in [3, 4, 5] {
            assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::FIELDS_B, want));
        }
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::FIELDS_BTN, 1));
        assert_eq!(f.step(&bs, Key::Left, true), Out::Move(id::FIELDS_BTN, 0));
        assert!(matches!(
            f.step(&bs, Key::Up, true),
            Out::Move(id::FIELDS_A, _)
        ));
        assert_eq!(f.step(&bs, Key::Ok, true), Out::Act);
    }

    /// 卡片、選歌關掉之後，框回到打開它的那一格，不是跳回播放鍵。
    #[test]
    fn closing_what_covers_the_player_returns_to_where_it_was_opened() {
        let player = blocks(&Snap {
            info_ready: true,
            info_tab: true,
            info_rows: vec![true],
            info_custom: true,
            ..tv()
        });
        let card = blocks(&Snap {
            fields: Some((vec![false, true], vec![false, true])),
            ..tv()
        });
        let browse = blocks(&Snap {
            browse_open: true,
            browse_len: 3,
            ..tv()
        });
        let mut f = Focus::default();
        f.set((id::INFO_PICK, 0));
        assert_eq!(f.step(&card, Key::Down, true), Out::Move(id::FIELDS_A, 1));
        f.step(&card, Key::Down, true);
        assert_eq!(
            f.step(&player, Key::Down, true),
            Out::Move(id::INFO_PICK, 0)
        );
        // 選歌裡叫出選單卡、收掉：回選歌的那一列；選歌也關掉：回播放器的那一格
        f.step(&browse, Key::Down, true);
        f.step(&browse, Key::Down, true);
        assert_eq!(f.at, Some((id::B_ROWS, 1)));
        let sheet = blocks(&Snap {
            sheet_open: true,
            sheet: vec!["甲".into()],
            browse_open: true,
            browse_len: 3,
            ..tv()
        });
        assert_eq!(f.step(&sheet, Key::Down, true), Out::Move(id::SHEET, 0));
        assert_eq!(f.step(&browse, Key::Down, true), Out::Move(id::B_ROWS, 1));
        assert_eq!(
            f.step(&player, Key::Down, true),
            Out::Move(id::INFO_PICK, 0)
        );
        // 摸過螢幕（框收起來）之後照舊從一開始的地方畫起
        assert_eq!(
            f.step(&player, Key::Down, false),
            Out::Move(id::CTL, ctl::PLAY)
        );
    }

    /// 畫面重建（換歌、從編輯器回來）：回到播放器最後停的那一格，不是選歌或選單裡的。
    #[test]
    fn a_rebuilt_screen_resumes_at_the_last_player_stop() {
        assert!(Focus::default().resumed().is_none());
        let mut f = Focus::default();
        f.set((id::CTL, ctl::EDIT));
        f.set((id::MENU_POP, 2));
        f.set((id::B_ROWS, 5));
        assert_eq!(f.resumed().unwrap().at, Some((id::CTL, ctl::EDIT)));
    }

    /// 手機橫向：收起來的換清單、排序不走，清單照走。
    #[test]
    fn rows_hidden_on_a_short_screen_are_not_walked() {
        let s = Snap {
            queue_len: 2,
            queue_open: true,
            lists_ready: true,
            list_ops_ready: true,
            ..tv()
        };
        let has = |s: &Snap, id: i32| blocks(s).iter().any(|b| b.id == id);
        assert!(has(&s, id::LISTS) && has(&s, id::LIST_SORT) && has(&s, id::ROWS));
        let s = Snap { short: true, ..s };
        assert!(!has(&s, id::LISTS) && !has(&s, id::LIST_SORT) && has(&s, id::ROWS));
    }

    /// 多選中把清單收起來、切到「資訊」：不走看不見的清單。
    #[test]
    fn a_hidden_selection_is_not_walked() {
        let s = Snap {
            selecting: true,
            queue_len: 2,
            queue_open: true,
            info_ready: true,
            ..tv()
        };
        let has = |s: &Snap, id: i32| blocks(s).iter().any(|b| b.id == id);
        assert!(has(&s, id::SELECT) && !has(&s, id::CTL));
        for hidden in [
            Snap {
                queue_open: false,
                ..s.clone()
            },
            Snap {
                info_tab: true,
                ..s.clone()
            },
        ] {
            assert!(!has(&hidden, id::SELECT) && !has(&hidden, id::ROWS));
            assert!(has(&hidden, id::CTL));
        }
    }

    /// 卡片開著時長按確定：不在上面再打開選單。
    #[test]
    fn a_long_press_on_a_card_does_not_open_the_menu() {
        assert!(hold_opens_menu(&blocks(&tv())));
        for s in [
            Snap {
                perm_open: true,
                ..tv()
            },
            Snap {
                fields: Some((vec![true], vec![true])),
                ..tv()
            },
            Snap {
                browse_open: true,
                ..tv()
            },
        ] {
            assert!(!hold_opens_menu(&blocks(&s)));
        }
    }

    /// 清單一次移除很多首：框停在最後一首，不是跳走。
    #[test]
    fn nearest_clamps_to_a_much_shorter_list() {
        let b = Block::new(id::ROWS, 0, Kind::List, vec![true; 3]);
        assert_eq!(b.nearest(40), Some(2));
        let b = Block::new(id::ROWS, 0, Kind::List, vec![true, false]);
        assert_eq!(b.nearest(40), Some(0));
        assert_eq!(
            Block::new(id::ROWS, 0, Kind::List, Vec::new()).nearest(0),
            None
        );
    }

    #[test]
    fn multi_select_walks_the_rows_and_the_action_row() {
        let s = Snap {
            selecting: true,
            queue_open: true,
            queue_len: 2,
            ..tv()
        };
        let bs = blocks(&s);
        let mut f = Focus {
            at: Some((id::ROWS, 0)),
            ..Focus::default()
        };
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::ROWS, 1));
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::SELECT, 0));
        for _ in 0..3 {
            f.step(&bs, Key::Right, true);
        }
        assert_eq!(f.at, Some((id::SELECT, 1)));
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::SELECT_DO, 1));
        // 結束多選：回到清單剛才那一列
        let done = blocks(&Snap {
            queue_len: 2,
            queue_open: true,
            ..tv()
        });
        assert_eq!(
            f.clone().step(&done, Key::Down, true),
            Out::Move(id::ROWS, 1)
        );
        f.step(&bs, Key::Up, true);
        assert_eq!(f.step(&bs, Key::Up, true), Out::Move(id::ROWS, 1));
        assert_eq!(f.step(&bs, Key::Left, true), Out::Move(id::ROWS, 1));
    }

    #[test]
    fn the_info_tab_is_reachable_row_by_row() {
        let s = Snap {
            info_ready: true,
            info_tab: true,
            info_rows: vec![false, true, true],
            info_custom: true,
            ..tv()
        };
        let bs = blocks(&s);
        let mut f = Focus {
            at: Some((id::SIDE_HEAD, 1)),
            ..Focus::default()
        };
        let seen: Vec<_> = (0..5)
            .map(|_| {
                f.step(&bs, Key::Down, true);
                f.at.unwrap().0
            })
            .collect();
        assert_eq!(
            seen,
            [
                id::INFO_LEVEL,
                id::INFO_ROWS,
                id::INFO_ROWS,
                id::INFO_PICK,
                id::INFO_PICK
            ]
        );
    }

    #[test]
    fn the_search_box_is_the_last_stop_after_the_sources() {
        let s = Snap {
            browse_open: true,
            next_ready: true,
            sources: 3,
            browse_len: 1,
            ..tv()
        };
        let bs = blocks(&s);
        let mut f = Focus {
            at: Some((id::B_ROUTES, 2)),
            ..Focus::default()
        };
        assert_eq!(f.step(&bs, Key::Right, true), Out::Move(id::B_ROUTES, 3));
        assert_eq!(f.step(&bs, Key::Right, true), Out::Move(id::B_ROUTES, 3));
    }

    #[test]
    fn sheet_and_browse_and_modal() {
        let s = Snap {
            sheet_open: true,
            sheet: ["下一首播放", "加到清單…", "—", "歌曲資訊"]
                .map(String::from)
                .to_vec(),
            ..tv()
        };
        let bs = blocks(&s);
        let mut f = Focus::default();
        assert_eq!(f.step(&bs, Key::Down, false), Out::Move(id::SHEET, 0));
        f.step(&bs, Key::Down, true);
        // 分隔線跳過
        assert_eq!(f.step(&bs, Key::Down, true), Out::Move(id::SHEET, 3));
        let b = Snap {
            browse_open: true,
            browse_len: 5,
            ..tv()
        };
        let bs = blocks(&b);
        let mut f = Focus::default();
        assert_eq!(f.step(&bs, Key::Up, false), Out::Move(id::B_ROWS, 0));
        assert_eq!(f.step(&bs, Key::Up, true), Out::Move(id::B_FILTERS, 0));
        // 不能回上一層時「‹」跳過
        f.step(&bs, Key::Up, true);
        assert_eq!(f.at, Some((id::B_TOP, 1)));
        let m = Snap {
            modal: true,
            ..tv()
        };
        assert!(blocks(&m).is_empty());
    }

    #[test]
    fn safe_area_follows_the_setting_then_the_device() {
        let mut l = karastella_core::settings::Layer::default();
        assert!(safe_area(None, true));
        assert!(!safe_area(Some(&l), false));
        l.values.insert(
            vec!["player".into(), "safe_area".into()],
            karastella_core::settings::Value::Str("on".into()),
        );
        assert!(safe_area(Some(&l), false));
        l.values.insert(
            vec!["player".into(), "safe_area".into()],
            karastella_core::settings::Value::Str("off".into()),
        );
        assert!(!safe_area(Some(&l), true));
    }

    #[test]
    fn ok_short_and_long() {
        let mut p = OkPress::default();
        assert_eq!(p.down(false), None);
        assert_eq!(p.up(), Some(Key::Ok));
        assert_eq!(p.down(false), None);
        assert_eq!(p.down(true), Some(Key::Hold));
        assert_eq!(p.down(true), None);
        assert_eq!(p.up(), None);
    }
}
