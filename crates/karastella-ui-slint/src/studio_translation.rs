//! 「翻譯」面板（studio-ui §1.4、§1.9；Qt 版 `apps/karastella_studio/translation_panel.py`）。
//! 畫面是 `ui/pairpanel.slint` 的 `StudioPairPane`：主視窗右欄的「翻譯」分頁
//! （PV-406），資料經 `StudioPairTab` 給；「開著」＝右欄選到這一頁。
//!
//! - 上方選軌（照軌的排序，只列非主軌）；下面三欄：主歌詞是第幾行（或「未配對」）、主歌詞、這條軌。
//!   列的來源是核心 `pair_rows(軌)`（照歌詞表的順序，未配對的行排在它所屬的主歌詞行後面）。
//! - 空格子打字＝`add_pair_line`（同時歌詞照切分規則切、翻譯與羅馬字整行一個單位）；已有的格子打字＝原地改字；
//!   清空＝刪除那一行。Enter 或離開格子才提交。打點模式中不能編輯（格子變成唯讀的字）。
//! - 點一列＝跳至那一行（有這條軌的行就跳那一行，只有主歌詞行就跳主歌詞）；主視窗選取所在的列用強調色。
//! - 焦點在面板時「目前軌」是面板選的軌（軌設定、刪除目前軌、重新對齊到行照這個）：主視窗從 [`Panel::current_track`] 拿。
//! - 編輯：空格子打字＝核心 `add_pair_line`（同時歌詞照切分規則切、翻譯與羅馬字整行一個單位）；
//!   已有的格子改字＝呼叫主視窗的 `commit_text`（和歌詞表上原地改字完全同一條路，會丟時間時它自己開影響預覽）；
//!   清空＝刪除那一行（核心的行的指令作用在選取的行，所以先用 `jump` 把選取移過去，有自己的時間時開影響預覽）。
//!   編輯能力由主視窗接線時用 [`Panel::enable_editing`] 接上——沒接的話格子是唯讀的字（打點模式中也一樣）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use karastella_core::edit::session::{LineAction, Session, TrackRefusal};
use karastella_core::ir::{Id, TrackRole};
use karastella_core::settings::Value;
use slint::{ComponentHandle, Model};

fn t(s: &str) -> String {
    crate::studio_transform::plain(crate::tc("TranslationPanel", "", s))
}

/// 和軌的指令共用的句子（情境 `Tracks`，不重複登錄）。
fn tt(s: &str) -> String {
    crate::studio_transform::plain(crate::tc("Tracks", "", s))
}

/// 面板的一列（畫面要的字）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 主歌詞是第幾行，或「未配對」
    pub number: String,
    pub main: String,
    pub text: String,
    /// 這一列的格子能不能編輯（打點模式中不能）
    pub editable: bool,
    /// 主歌詞行（未配對的列是 None）
    pub main_line: Option<Id>,
    /// 這條軌上的行（還沒有時 None＝空格子）
    pub line: Option<Id>,
}

/// 可以選的軌（非主軌，照軌的排序）。
#[must_use]
pub fn tracks(s: &Session) -> Vec<(Id, String)> {
    s.document()
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, x)| x.role != TrackRole::Main)
        .map(|(i, x)| (x.id, crate::studio_table::track_name(&s.track_label(i))))
        .collect()
}

/// 一條軌都沒有時的說明（有軌時空字串）。
#[must_use]
pub fn empty_note(has_track: bool) -> String {
    if has_track {
        String::new()
    } else {
        t("尚無翻譯、羅馬字或同時歌詞軌：請從「歌詞 ▸ 軌」選單新增。")
    }
}

/// 面板的列（`editable`＝這一欄的格子能不能編輯：要接上編輯能力、而且不在打點模式）。
pub fn rows(s: &Session, track: Id, editable: bool) -> Result<Vec<Row>, TrackRefusal> {
    Ok(s.pair_rows(track)?
        .into_iter()
        .map(|r| Row {
            number: match r.number {
                Some(k) => k.to_string(),
                None => t("未配對"),
            },
            main: r.main_text,
            text: r.text,
            editable,
            main_line: r.main,
            line: r.line,
        })
        .collect())
}

/// 欄位的標題（行、主歌詞、這條軌的軌名）。
#[must_use]
pub fn headers(track_name: &str) -> (String, String, String) {
    (t("行"), t("主歌詞"), track_name.to_string())
}

/// 做不了的原因（和軌的指令共用一套說法）。
#[must_use]
pub fn refusal_text(r: TrackRefusal) -> String {
    crate::studio_tracks::refusal_text(r)
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 主視窗交給「翻譯」面板的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 打點模式中（格子變成唯讀的字）
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 跳至某一軌的某一行（主視窗換選取、捲到那一列）
    pub jump: Rc<dyn Fn(Id, Id)>,
    /// 這裡改了文件（新增、刪除配對行）：歌詞表、即時預覽、時間軸跟著換
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
}

/// 原地改字（主視窗的 `commit_text`：軌、行、新的文字；會丟時間時它自己開影響預覽）。
pub type CommitText = Rc<dyn Fn(Id, Id, String)>;

/// 設定值（全域疊上這份專案的覆寫；用來組切分規則）。
pub type Setting = Rc<dyn Fn(&Session, &[&str]) -> Option<Value>>;

/// 留住開著的影響預覽（主視窗的 `impact_dlg`）。
pub type KeepImpact = Rc<dyn Fn(crate::StudioImpactDialog)>;

/// 編輯要用的東西：主視窗接線時用 [`Panel::enable_editing`] 交過來。
struct Editing {
    commit_text: CommitText,
    setting: Setting,
    keep_impact: KeepImpact,
}

/// 右欄的第幾頁是翻譯（屬性 0、讀音 1、翻譯 2、驗證 3）。
pub const TAB: i32 = 2;

/// 「翻譯」分頁（主視窗右欄）。
pub struct Panel {
    host: Host,
    /// 主視窗（[`Panel::attach`] 之後才有）
    ui: RefCell<Option<slint::Weak<crate::StudioWindow>>>,
    /// 右欄選著這一頁
    open: Cell<bool>,
    /// 面板選著的軌
    track: Cell<Option<Id>>,
    /// 目前畫出來的列（點一列、提交時對回行）
    rows: RefCell<Vec<Row>>,
    /// 視窗有沒有焦點（主視窗問「目前軌」時用）
    focused: Cell<bool>,
    /// 格子裡打了、還沒提交的（那一條軌, 那一列, 字）。清單重畫時格子整個換掉，不會說「焦點離開了」，所以自己記著
    /// （[`Panel::finish`]）
    draft: RefCell<Option<(Id, Row, String)>>,
    /// 接上編輯能力之後才能編輯
    editing: RefCell<Option<Editing>>,
}

impl Panel {
    #[must_use]
    pub fn new(host: Host) -> Rc<Panel> {
        Rc::new(Panel {
            host,
            ui: RefCell::new(None),
            open: Cell::new(false),
            track: Cell::new(None),
            rows: RefCell::new(Vec::new()),
            focused: Cell::new(false),
            draft: RefCell::new(None),
            editing: RefCell::new(None),
        })
    }

    /// 接上編輯能力（主視窗接線時呼叫一次。沒呼叫的話格子是唯讀的字）。
    pub fn enable_editing(
        &self,
        commit_text: CommitText,
        setting: Setting,
        keep_impact: KeepImpact,
    ) {
        *self.editing.borrow_mut() = Some(Editing {
            commit_text,
            setting,
            keep_impact,
        });
    }

    /// 這一欄現在能不能編輯（接上編輯能力、而且不在打點模式）。
    fn editable(&self) -> bool {
        self.editing.borrow().is_some() && !(self.host.tapping)()
    }

    /// 分頁開著沒（右欄選著這一頁；主視窗的工作區要讀）。
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    fn window(&self) -> Option<crate::StudioWindow> {
        self.ui.borrow().as_ref().and_then(slint::Weak::upgrade)
    }

    /// 接到主視窗右欄的翻譯分頁（主視窗建好之後呼叫一次）：分頁的回呼接到這裡。
    pub fn attach(self: &Rc<Self>, ui: &crate::StudioWindow) {
        *self.ui.borrow_mut() = Some(ui.as_weak());
        let g = ui.global::<crate::StudioPairTab>();
        let me = Rc::downgrade(self);
        g.on_track_changed(move || {
            if let Some(me) = me.upgrade() {
                let i = me.window().map_or(0, |ui| {
                    usize::try_from(ui.global::<crate::StudioPairTab>().get_track_index())
                        .unwrap_or(0)
                });
                let id = me.track_at(i);
                me.track.set(id);
                me.refresh();
            }
        });
        let me = Rc::downgrade(self);
        g.on_row_clicked(move |i| {
            if let Some(me) = me.upgrade() {
                // 先記下點的是哪一列：提交上一格可能多一列、少一列
                let row = me
                    .rows
                    .borrow()
                    .get(usize::try_from(i).unwrap_or(0))
                    .cloned();
                let go = me.finish();
                me.focused.set(true);
                if let Some(row) = row.filter(|_| go) {
                    me.jump_to(&row);
                }
            }
        });
        let me = Rc::downgrade(self);
        g.on_edited(move |i, text| {
            if let Some(me) = me.upgrade() {
                let row = me
                    .rows
                    .borrow()
                    .get(usize::try_from(i).unwrap_or(0))
                    .cloned();
                let draft = me
                    .track
                    .get()
                    .zip(row)
                    .map(|(t, r)| (t, r, text.to_string()));
                me.show_draft(if draft.is_some() { i } else { -1 }, &text);
                *me.draft.borrow_mut() = draft;
            }
        });
        let me = Rc::downgrade(self);
        g.on_committed(move |_, _| {
            // 打了什麼看草稿：沒有草稿＝沒有改過，或剛才已經收尾了（格子的字這時可能還是舊的）
            if let Some(me) = me.upgrade() {
                me.focused.set(true);
                me.commit_draft();
            }
        });
    }

    /// 清單捲動把格子拆掉再建時要顯示的字（`row` -1＝沒有）。
    fn show_draft(&self, row: i32, text: &str) {
        if let Some(ui) = self.window() {
            let g = ui.global::<crate::StudioPairTab>();
            g.set_draft_row(row);
            g.set_draft(text.into());
        }
    }

    /// 有沒有打到一半、還沒提交的。
    #[must_use]
    pub fn typing(&self) -> bool {
        self.draft.borrow().is_some()
    }

    /// 換文件：打到一半的不要（行的編號是舊文件的）。
    pub fn forget(&self) {
        // 焦點先離開：輸入法還沒確定的字這時會再進來一次
        if let Some(ui) = self.window().filter(|_| self.has_focus()) {
            ui.invoke_end_typing();
        }
        *self.draft.borrow_mut() = None;
        self.show_draft(-1, "");
        self.focus_gone();
    }

    /// 焦點在格子裡嗎（格子拆掉時不會說焦點離開了，所以收尾、重畫之後都要歸零）。
    fn has_focus(&self) -> bool {
        self.window()
            .is_some_and(|ui| ui.global::<crate::StudioPairTab>().get_focused())
    }

    fn focus_gone(&self) {
        if let Some(ui) = self.window() {
            ui.global::<crate::StudioPairTab>().set_focused(false);
        }
    }

    /// 格子裡打到一半的先收尾（同按 Enter）：點另一列、換分頁、進打點模式、儲存、關閉之前叫。沒有在打就什麼都不做。
    /// 回 false＝跳出要先回答的對話框（影響預覽），這時不能接著存檔、關閉。
    pub fn finish(self: &Rc<Self>) -> bool {
        if let Some(ui) = self.window().filter(|_| self.has_focus()) {
            ui.invoke_end_typing();
            self.focus_gone();
        }
        // 上面那一步會確定輸入法還沒確定的字，所以現在才拿
        self.commit_draft()
    }

    /// 打字的那一列現在還是原來的樣子嗎：改過了＝None（蓋回去會弄壞那一次的結果）；那一行不在了（例：復原掉剛新增的
    /// 那一行）＝同一行主歌詞旁空著的那一格。
    fn still(&self, track: Id, mut row: Row) -> Option<Row> {
        let mut now = Vec::new();
        (self.host.with_session)(&mut |s: &mut Session| {
            now = s.pair_rows(track).unwrap_or_default();
        });
        if let Some(line) = row.line {
            if let Some(r) = now.iter().find(|r| r.line == Some(line)) {
                return (r.text == row.text).then_some(row);
            }
            row.line = None;
            row.text.clear();
        }
        let main = row.main_line?;
        now.iter()
            .any(|r| r.main == Some(main) && r.line.is_none())
            .then_some(row)
    }

    /// 提交草稿（沒有就什麼都不做）。選取已經在別行時留在那裡。
    fn commit_draft(self: &Rc<Self>) -> bool {
        let Some((track, row, text)) = self.draft.borrow_mut().take() else {
            return true;
        };
        self.show_draft(-1, "");
        let Some(row) = self.still(track, row) else {
            println!("翻譯面板：那一行在打字的期間變了，不套用");
            (self.host.status)(&crate::tc(
                "TextEditing",
                "",
                "此行在輸入期間已變更，輸入的文字未套用。",
            ));
            return false;
        };
        println!("翻譯面板：提交打好的那一格");
        // 改已有的行會把選取移到那一行：原本選在別行（含同一行的主歌詞）時放回去，接著的指令才作用在原本選的地方
        let mut elsewhere = None;
        let mut from = 0;
        (self.host.with_session)(&mut |s: &mut Session| {
            let now = s.selection();
            let there = now.line.is_some_and(|(_, l)| Some(l) != row.line);
            elsewhere = there.then_some(now);
            from = s.revision();
        });
        let ui = self.window();
        let waiting = || ui.as_ref().map_or(0, crate::window_stack::waiting);
        let before = waiting();
        self.commit_row(track, &row, &text);
        if waiting() > before {
            // 要看影響預覽：畫面的標示跟著改的那一行
            if let Some(line) = row.line.filter(|_| !text.trim().is_empty()) {
                (self.host.jump)(track, line);
            }
            return false;
        }
        if let Some(sel) = elsewhere {
            let mut back = false;
            (self.host.with_session)(&mut |s: &mut Session| {
                let there = sel.line.is_some_and(|(t, l)| s.row_of(t, l).is_some());
                if there && s.selection() != sel {
                    s.select(sel);
                    back = true;
                }
            });
            if back {
                self.refresh();
                (self.host.changed)();
            }
        }
        // 字有改、文件沒有變＝核心不收（狀態列寫了原因）
        let mut now = from;
        (self.host.with_session)(&mut |s: &mut Session| now = s.revision());
        now != from || text.trim() == row.text.trim()
    }

    /// 右欄換頁了（主視窗的 side-tab 變了時呼叫）：選到這一頁＝開著、重填；離開＝關著。
    pub fn set_open(self: &Rc<Self>, on: bool) {
        if self.open.get() == on {
            return;
        }
        self.finish();
        self.open.set(on);
        self.focused.set(on);
        if on {
            // 第一次開：選第一條非主軌
            if self.track.get().is_none() {
                self.track.set(self.track_at(0));
            }
            self.refresh();
        }
    }

    /// 右鍵、選單鍵打開軌的選單（S17）：焦點算在面板，軌 ▸ 的指令作用在這裡選的軌（同 Qt 版 `_track_menu`）。
    /// 回這條軌（面板沒開著、沒有軌時 None）。
    pub fn focus_for_menu(&self) -> Option<Id> {
        if !self.is_open() {
            return None;
        }
        self.focused.set(true);
        self.track.get()
    }

    /// 歌詞表或時間軸拿到焦點：目前軌改看那裡的選取。
    pub fn surface_focused(&self) {
        self.focused.set(false);
    }

    /// 最後用的是這個面板時面板選的軌，否則 None（主視窗的「目前軌」照這個；焦點移到別的面板時不變，studio-ui §2.2）。
    #[must_use]
    pub fn current_track(&self) -> Option<Id> {
        (self.is_open() && self.focused.get())
            .then(|| self.track.get())
            .flatten()
    }

    /// 檢視 ▸ 面板 ▸ 翻譯：右欄切到這一頁，或（已經在這一頁時）回到屬性頁。
    pub fn toggle(self: &Rc<Self>) {
        let Some(ui) = self.window() else { return };
        if self.open.get() {
            self.set_open(false);
            if ui.get_side_tab() == TAB {
                ui.set_side_tab(0);
            }
        } else {
            ui.set_side_tab(TAB);
            self.set_open(true);
        }
    }

    /// 第 `i` 條可選的軌。
    fn track_at(&self, i: usize) -> Option<Id> {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = tracks(s).get(i).map(|(id, _)| *id);
        });
        out
    }

    /// 點一列：跳至那一行（有這條軌的行就跳那一行，只有主歌詞行就跳主歌詞）。
    fn jump_to(&self, row: &Row) {
        let track = self.track.get();
        match (row.line, track, row.main_line) {
            (Some(line), Some(t), _) => (self.host.jump)(t, line),
            (None, _, Some(main)) => {
                let mut main_track = None;
                (self.host.with_session)(&mut |s: &mut Session| {
                    main_track = s.document().main_track().map(|m| m.id);
                });
                if let Some(mt) = main_track {
                    (self.host.jump)(mt, main);
                }
            }
            _ => {}
        }
    }

    /// 文件或選取改了（主視窗呼叫）／自己改了之後：重畫面板。
    pub fn refresh(self: &Rc<Self>) {
        if !self.open.get() {
            return;
        }
        // 下面會把格子整個換掉：打到一半的先收尾
        self.finish();
        let Some(ui) = self.window() else { return };
        let w = ui.global::<crate::StudioPairTab>();
        let editable = self.editable();
        let (mut list, mut rows, mut current, mut name) =
            (Vec::new(), Vec::new(), -1, String::new());
        let (mut main_font, mut font) = ("", "");
        (self.host.with_session)(&mut |s: &mut Session| {
            let fonts = crate::studio_table::track_families(s.document());
            main_font = s
                .document()
                .main_track()
                .and_then(|m| fonts.get(&m.id).copied())
                .unwrap_or("");

            list = tracks(s);
            // 選著的軌不在了（刪掉、改成主軌）時改成第一條
            let want = match self.track.get() {
                Some(id) if list.iter().any(|(x, _)| *x == id) => Some(id),
                _ => list.first().map(|(id, _)| *id),
            };
            self.track.set(want);
            font = want.and_then(|t| fonts.get(&t).copied()).unwrap_or("");
            if let Some(id) = want {
                name = list
                    .iter()
                    .find(|(x, _)| *x == id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_default();
                rows = self::rows(s, id, editable).unwrap_or_default();
                // 主視窗的選取在這條軌的哪一列
                if let Some((st, sl)) = s.selection().line {
                    current = rows
                        .iter()
                        .position(|r| {
                            (st == id && r.line == Some(sl))
                                || (st != id && r.main_line == Some(sl))
                        })
                        .and_then(|k| i32::try_from(k).ok())
                        .unwrap_or(-1);
                }
            }
        });
        let (h_number, h_main, h_column) = headers(&name);
        w.set_text(crate::PairPanelText {
            title: t("翻譯").into(),
            // 標籤留著助記符：Alt＋K 把焦點移到軌的下拉（PV-502）
            track: crate::tc("TranslationPanel", "", "軌(&K)：").into(),
            number: h_number.into(),
            main: h_main.into(),
            column: h_column.into(),
        });
        let index = self
            .track
            .get()
            .and_then(|id| list.iter().position(|(x, _)| *x == id))
            .unwrap_or(0);
        w.set_tracks(slint::ModelRc::new(slint::VecModel::from(
            list.iter()
                .map(|(_, n)| slint::SharedString::from(n.as_str()))
                .collect::<Vec<_>>(),
        )));
        w.set_track_index(i32::try_from(index).unwrap_or(0));
        w.set_note(empty_note(!list.is_empty()).into());
        w.set_rows(slint::ModelRc::new(slint::VecModel::from(
            rows.iter()
                .map(|r| crate::PairPanelRow {
                    number: r.number.as_str().into(),
                    main: r.main.as_str().into(),
                    text: r.text.as_str().into(),
                    editable: r.editable,
                })
                .collect::<Vec<_>>(),
        )));
        w.set_current(current);
        self.focus_gone();
        w.set_main_font(main_font.into());
        w.set_font(font.into());
        *self.rows.borrow_mut() = rows;
    }

    /// 格子提交了（Enter 或離開）：空的＝新增配對行、改過＝原地改字、清空＝刪除那一行。
    fn commit_row(self: &Rc<Self>, track: Id, row: &Row, text: &str) {
        if !self.editable() {
            if self.editing.borrow().is_some() {
                (self.host.status)(&t("打點模式中無法編輯翻譯面板。"));
            }
            self.refresh();
            return;
        }
        let text = text.trim();
        match (row.line, row.main_line) {
            // 已有的行：清空＝刪除，改過＝原地改字
            (Some(line), _) => {
                if text.is_empty() {
                    self.delete_line(track, line);
                } else if text != row.text.trim() {
                    let f = self
                        .editing
                        .borrow()
                        .as_ref()
                        .map(|e| Rc::clone(&e.commit_text));
                    if let Some(f) = f {
                        f(track, line, text.to_string());
                    }
                    self.refresh();
                }
            }
            // 空格子：新增配對到那一行主歌詞的行（空的就什麼都不做）
            (None, Some(main)) if !text.is_empty() => {
                self.add_line(track, main, text);
            }
            _ => {}
        }
    }

    /// 空格子打字：新增配對到 `main` 的行（同時歌詞照切分規則切）。
    fn add_line(self: &Rc<Self>, track: Id, main: Id, text: &str) {
        let setting = self
            .editing
            .borrow()
            .as_ref()
            .map(|e| Rc::clone(&e.setting));
        let Some(setting) = setting else { return };
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let table = setting(s, &["editor", "segment_rules"]);
            let latin = setting(s, &["editor", "latin_split"]);
            let rules = crate::studio_seg::rules(table.as_ref(), latin.as_ref());
            out = Some(s.add_pair_line(track, main, text, &rules).map(|_| ()));
        });
        match out {
            Some(Ok(())) => {
                self.refresh();
                (self.host.changed)();
                (self.host.status)(
                    &crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）")
                        .replace("{0}", &t("新增配對行")),
                );
            }
            Some(Err(e)) => {
                (self.host.status)(&refusal_text(e));
                self.refresh();
            }
            None => {}
        }
    }

    /// 清空格子：刪除那一行（核心的行的指令作用在選取的行，所以先把選取移過去）。
    fn delete_line(self: &Rc<Self>, track: Id, line: Id) {
        (self.host.jump)(track, line);
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.line_apply(LineAction::Delete));
        });
        match out {
            // 沒有要你看的：刪掉了
            Some(Ok(Ok(_))) => {
                self.refresh();
                (self.host.changed)();
                (self.host.status)(
                    &crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）")
                        .replace("{0}", &crate::studio_lineops::title(LineAction::Delete)),
                );
            }
            // 有自己的時間：開影響預覽（和歌詞表的「行 ▸ 刪除」同一套）
            Some(Ok(Err(plan))) => self.delete_preview(&plan),
            Some(Err(e)) => {
                (self.host.status)(&crate::studio_lineops::refusal_text(e));
                self.refresh();
            }
            None => {}
        }
    }

    /// 刪除那一行的影響預覽（按「套用」才 `line_commit`）。
    fn delete_preview(self: &Rc<Self>, plan: &karastella_core::edit::session::LinePlan) {
        let (mut rows, mut summary) = (Vec::new(), String::new());
        (self.host.with_session)(&mut |s: &mut Session| {
            rows = crate::studio_lineops::rows(s, plan).0;
            summary = crate::studio_lineops::summary(plan, s);
        });
        let (me, rev, losses) = (Rc::downgrade(self), plan.revision, plan.losses());
        let count = rows.len();
        let opened = crate::studio_impact::open(
            &crate::studio_lineops::title(LineAction::Delete),
            &rows,
            &summary,
            losses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    let mut out = None;
                    (me.host.with_session)(&mut |s: &mut Session| {
                        out = Some(s.line_commit(rev).map(|_| ()));
                    });
                    match out {
                        Some(Ok(())) => {
                            me.refresh();
                            (me.host.changed)();
                            (me.host.status)(
                                &crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）").replace(
                                    "{0}",
                                    &crate::studio_lineops::title(LineAction::Delete),
                                ),
                            );
                        }
                        Some(Err(e)) => {
                            (me.host.status)(&crate::studio_lineops::refusal_text(e));
                        }
                        None => {}
                    }
                }
            },
            |_| {},
        );
        match opened {
            Ok(d) => {
                if let Some(e) = self.editing.borrow().as_ref() {
                    (e.keep_impact)(d);
                }
            }
            Err(_) => (self.host.status)(&tt("無法開啟視窗。")),
        }
        self.refresh();
    }

    /// 測試用：`pairpanel.toggle`、`pairpanel.track:<第幾條>`、`pairpanel.row:<第幾列>`、`pairpanel.dump`、
    /// `pairpanel.text:<第幾列>:<文字>`（提交那一格；空文字＝清空）、`pairpanel.type:<第幾列>:<文字>`（打了、還沒提交）。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        let Some(rest) = cmd.strip_prefix("pairpanel.") else {
            return false;
        };
        if rest == "toggle" {
            self.toggle();
            println!(
                "測試：翻譯面板 {}",
                if self.is_open() { "開了" } else { "關了" }
            );
            return true;
        }
        let ui = self.window();
        let Some(ui) = ui.filter(|_| self.open.get()) else {
            println!("測試：翻譯面板沒開著");
            return true;
        };
        let w = ui.global::<crate::StudioPairTab>();
        if let Some(i) = rest
            .strip_prefix("track:")
            .and_then(|v| v.parse::<i32>().ok())
        {
            w.set_track_index(i);
            w.invoke_track_changed();
        } else if let Some(i) = rest
            .strip_prefix("row:")
            .and_then(|v| v.parse::<i32>().ok())
        {
            w.invoke_row_clicked(i);
        } else if let Some(v) = rest.strip_prefix("text:") {
            let (i, text) = v.split_once(':').unwrap_or((v, ""));
            match i.parse::<i32>() {
                Ok(i) => {
                    w.invoke_edited(i, text.into());
                    w.invoke_committed(i, text.into());
                }
                Err(_) => println!("測試：翻譯面板看不懂 {cmd}"),
            }
        } else if let Some(v) = rest.strip_prefix("type:") {
            let (i, text) = v.split_once(':').unwrap_or((v, ""));
            w.invoke_edited(i.parse().unwrap_or(0), text.into());
        } else if rest != "dump" {
            println!("測試：翻譯面板看不懂 {cmd}");
            return true;
        }
        println!(
            "測試：翻譯面板 軌 {}／{}「{}」、{} 列、目前第 {} 列、說明「{}」",
            w.get_track_index(),
            w.get_tracks().row_count(),
            w.get_text().column,
            w.get_rows().row_count(),
            w.get_current(),
            w.get_note()
        );
        println!(
            "測試：翻譯分頁 右欄第 {} 頁（翻譯＝{TAB}）、字型「{}」／「{}」",
            ui.get_side_tab(),
            w.get_main_font(),
            w.get_font()
        );
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn empty_note_tells_you_how_to_add_a_track() {
        assert!(empty_note(true).is_empty(), "有軌的時候不寫說明");
        let note = empty_note(false);
        assert!(note.contains("軌」選單新增"), "寫明怎麼加一條：{note}");
    }

    #[test]
    fn headers_use_the_track_name_for_the_third_column() {
        let (a, b, c) = headers("翻譯 1");
        assert!(!a.is_empty() && !b.is_empty());
        assert_eq!(c, "翻譯 1");
    }

    #[test]
    fn editing_is_off_until_the_main_window_hooks_it_up() {
        let panel = Panel::new(Host {
            with_session: Rc::new(|_: &mut dyn FnMut(&mut Session)| false),
            tapping: Rc::new(|| false),
            jump: Rc::new(|_, _| {}),
            changed: Rc::new(|| {}),
            status: Rc::new(|_: &str| {}),
        });
        assert!(!panel.editable(), "沒接上編輯能力時格子是唯讀的");
        panel.enable_editing(
            Rc::new(|_, _, _| {}),
            Rc::new(|_: &Session, _: &[&str]| None),
            Rc::new(|_| {}),
        );
        assert!(panel.editable(), "接上之後就能編輯");
    }

    #[test]
    fn tapping_turns_editing_off_again() {
        let panel = Panel::new(Host {
            with_session: Rc::new(|_: &mut dyn FnMut(&mut Session)| false),
            tapping: Rc::new(|| true),
            jump: Rc::new(|_, _| {}),
            changed: Rc::new(|| {}),
            status: Rc::new(|_: &str| {}),
        });
        panel.enable_editing(
            Rc::new(|_, _, _| {}),
            Rc::new(|_: &Session, _: &[&str]| None),
            Rc::new(|_| {}),
        );
        assert!(!panel.editable(), "打點模式中整欄唯讀");
    }

    #[test]
    fn refusals_are_the_same_sentences_as_the_track_commands() {
        assert_eq!(
            refusal_text(TrackRefusal::MainTrack),
            crate::studio_tracks::refusal_text(TrackRefusal::MainTrack)
        );
        assert!(!refusal_text(TrackRefusal::AlreadyPaired).is_empty());
    }
}
