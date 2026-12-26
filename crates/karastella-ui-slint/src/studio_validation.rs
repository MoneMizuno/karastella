//! 驗證面板（studio-ui §1.3、§1.6、S14；Qt 版 `apps/karastella_studio/validation.py`）。
//!
//! - 清單由核心給：讀檔的診斷（描述原檔）＋結構與時間規則、曲目資訊的檢查（照目前的文件）＋漏編的停留字元提醒
//!   （`[reminders] stall_autofill` 不是 never 時）＋開檔時辨識的建議。和 Qt 版綁定的 `Session.validate` 同一個組法。
//! - 位置照 diagnostics §3.4 的寫法；按兩下或「跳至」選到那一站（指到讀音的某一段時選到那一段；打點中照舊選單位）。
//! - 篩選（錯誤、警告、資訊、提醒）是選單的勾選指令 `tools.validate.filter.*`；沒有問題時寫「沒有問題」，不是空清單。
//! - 快速修正（依診斷代碼，`studio_tidy::QUICK_FIX`；都先預覽）、複製、此類提醒不再顯示（只在提醒類）、略過這一項（只在辨識的建議）。
//!
//! 主視窗只要給 [`Host`]；改了文件之後呼叫 [`Panel::changed`]（過一下才重跑），打點中延後到離開打點。
//! 畫面是主視窗右欄的「驗證」分頁（PV-406），資料經 `StudioValidationTab` 給。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::diag::{Diagnostic, Location, Severity};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{Place, Session, StallOptions};
use karastella_core::ir::Id;
use karastella_core::settings::Value;
use slint::{ComponentHandle, ModelRc, VecModel};

/// 篩選的指令 ID（嚴重度的順序：錯誤、警告、資訊、提醒）。
pub const FILTERS: [&str; 4] = [
    "tools.validate.filter.error",
    "tools.validate.filter.warning",
    "tools.validate.filter.info",
    "tools.validate.filter.reminder",
];

/// 這一塊的指令 ID（篩選另外在 [`FILTERS`]）。
pub const IDS: [&str; 7] = [
    "view.panel.validation",
    "tools.validate.now",
    "tools.validate.goto",
    "tools.validate.next",
    "tools.validate.prev",
    "tools.validate.dontShow",
    "tools.validate.skip",
];

/// 改了文件之後過這麼久才重跑（連續的改動合併成一次；Qt 版 `DEBOUNCE_MS`）。
pub const DEBOUNCE_MS: u64 = 150;

/// 提醒類的代碼 → `[reminders]` 的鍵（space-pullback §4）。
pub const REMINDER_KEYS: [(&str, &str); 1] = [("stall.untagged", "stall_autofill")];

fn tv(s: &str) -> String {
    crate::tc("Validation", "", s)
}

fn rank(s: Severity) -> usize {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
        Severity::Reminder => 3,
    }
}

/// 嚴重度的字。
#[must_use]
pub fn severity_text(s: Severity) -> String {
    tv(match s {
        Severity::Error => "錯誤",
        Severity::Warning => "警告",
        Severity::Info => "資訊",
        Severity::Reminder => "提醒",
    })
}

/// 診斷從哪裡來。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// 讀檔（描述原檔）
    Read,
    /// 結構與時間規則、曲目資訊、停留字元提醒（照目前的文件）
    Check,
    /// 開檔時辨識的建議
    Recognize,
}

/// 一項。
#[derive(Clone, Debug)]
pub struct Entry {
    pub source: Source,
    pub diag: Diagnostic,
    /// 指到 IR 的位置（沒有位置時 None）
    pub place: Option<Place>,
}

impl Entry {
    fn at(&self) -> Option<&Location> {
        self.diag.at.as_ref()
    }

    /// 排序：在表上的照列、單位、原檔行、嚴重度（Qt 版 `Entry.key`）。
    fn key(&self) -> (bool, usize, i64, u32, usize) {
        let p = self.place.as_ref();
        let row = p.and_then(|p| p.row);
        (
            row.is_none(),
            row.unwrap_or(0),
            p.and_then(|p| p.word)
                .map_or(-1, |w| i64::try_from(w).unwrap_or(i64::MAX)),
            self.at().and_then(|a| a.src_line).unwrap_or(0),
            rank(self.diag.severity),
        )
    }

    /// 講的是哪一行。
    fn line_id(&self) -> Option<Id> {
        self.place.as_ref().and_then(|p| p.line_id)
    }
}

/// 原檔位置（「原檔第 3 行第 5 字」）。
#[must_use]
pub fn source_text(at: Option<&Location>) -> String {
    let Some(at) = at else { return String::new() };
    match (at.src_line, at.src_col) {
        (Some(l), Some(c)) => tv("原檔第 {0} 行第 {1} 字")
            .replace("{0}", &l.to_string())
            .replace("{1}", &c.to_string()),
        (Some(l), None) => tv("原檔第 {0} 行").replace("{0}", &l.to_string()),
        _ => String::new(),
    }
}

/// 位置欄（diagnostics §3.4）：IR 位置優先；行不在了時改寫原檔位置（不能跳至）。
#[must_use]
pub fn place_text(e: &Entry) -> String {
    match (e.place.as_ref(), e.at()) {
        (Some(p), Some(at)) => place_line(p, at),
        _ => String::new(),
    }
}

/// 一個位置寫成字（匯出時會失去的位置也用它）。
#[must_use]
pub fn place_line(p: &Place, at: &Location) -> String {
    if let Some(n) = p.number {
        let mut text = match &p.label {
            None => tv("第 {0} 行").replace("{0}", &n.to_string()),
            Some(l) => tv("〈{0}〉 #{1}")
                .replace("{0}", &crate::studio_table::track_name(l))
                .replace("{1}", &n.to_string()),
        };
        if let Some(w) = p.word {
            text += &tv("第 {0} 個").replace("{0}", &(w + 1).to_string());
            if let Some(r) = at.reading {
                text += &if r == 0 {
                    tv("的讀音")
                } else {
                    tv("的第 {0} 份讀音").replace("{0}", &(r + 1).to_string())
                };
                if let Some(sg) = at.segment {
                    text += &tv("第 {0} 段").replace("{0}", &(sg + 1).to_string());
                }
            }
        }
        return text;
    }
    if let Some(tag) = at.tag {
        return tv("檔頭標籤第 {0} 個").replace("{0}", &(tag + 1).to_string());
    }
    let src = source_text(Some(at));
    if !src.is_empty() {
        return src;
    }
    if p.track {
        let name = p.label.as_ref().map_or_else(
            || crate::tc("LyricsTable", "", "主歌詞"),
            crate::studio_table::track_name,
        );
        return tv("〈{0}〉").replace("{0}", &name);
    }
    String::new()
}

/// 訊息欄（代碼的句子；查不到時照代碼）。
#[must_use]
pub fn message_text(e: &Entry) -> String {
    crate::codes::code_text(&e.diag.code, &e.diag.args)
}

/// 收集清單用的設定。
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// 音檔的長度（有效時間；沒有時照文件推）
    pub duration_ms: Option<i64>,
    /// 最後一個字的上限（0＝預設）
    pub cap_ms: i64,
    /// 同一個代碼最多幾條（`limits.diagnostics_per_code`；預設 200）
    pub per_code: usize,
    /// 漏編的停留字元提醒：（補完的設定, 偵測的間隔）；不提醒時 None
    pub stall: Option<(StallOptions, i64)>,
    /// 舊檔的臨時記號（`[legacy]`）
    pub markers: Vec<char>,
}

/// 收集清單（和 Qt 版綁定的 `Session.validate` 同一個組法），照位置排好。
#[must_use]
pub fn collect(s: &Session, o: &Options) -> Vec<Entry> {
    use karastella_core::time::TimeContext;
    let per = o.per_code.max(1);
    let cap = if o.cap_ms > 0 {
        o.cap_ms
    } else {
        TimeContext::DEFAULT_CAP_MS
    };
    let ctx = match o.duration_ms {
        Some(d) => TimeContext::with_audio(d).with_cap(cap),
        None => TimeContext::without_audio(s.document()).with_cap(cap),
    };
    let mut checked = s.validate(ctx, per);
    let mut meta = s.meta_checks(&o.markers);
    karastella_core::diag::cap_per_code(&mut meta, per);
    // 「被截斷」的提示排在最後：曲目資訊的診斷插在它們前面
    let (notes, meta): (Vec<_>, Vec<_>) =
        meta.into_iter().partition(|d| d.code == "diag.truncated");
    let at = checked
        .iter()
        .position(|d| d.code == "diag.truncated")
        .unwrap_or(checked.len());
    checked.splice(at..at, meta);
    checked.extend(notes);
    if let Some((stall, gap)) = &o.stall {
        let mut more = s.stall_reminders(stall, *gap);
        karastella_core::diag::cap_per_code(&mut more, per);
        checked.extend(more);
    }
    let suggestions = s.recognition_suggestions();
    let mut out: Vec<Entry> = s
        .read_diagnostics()
        .iter()
        .map(|d| (Source::Read, d))
        .chain(checked.iter().map(|d| (Source::Check, d)))
        .chain(suggestions.iter().map(|d| (Source::Recognize, d)))
        .map(|(source, d)| Entry {
            source,
            diag: d.clone(),
            place: d.at.as_ref().map(|at| s.place(at)),
        })
        .collect();
    out.sort_by_key(Entry::key);
    out
}

/// 標在歌詞表的行與單位上的（studio-ui §1.2；Qt 版 `_mark_table`）：即時驗證的錯誤與警告，照面板的篩選（`on`）。
/// 讀檔的診斷描述原檔、改了也不會消失，不標。
#[must_use]
pub fn table_problems(entries: &[Entry], on: [bool; 4]) -> crate::studio_table::Problems {
    let mut out = crate::studio_table::Problems::new();
    for e in entries {
        let level = match e.diag.severity {
            Severity::Error => 2,
            Severity::Warning => 1,
            Severity::Info | Severity::Reminder => continue,
        };
        if e.source != Source::Check || !on[rank(e.diag.severity)] {
            continue;
        }
        let Some(p) = &e.place else { continue };
        let (Some(t), Some(l)) = (p.track_id, p.line_id) else {
            continue;
        };
        let line = out.entry((t, l)).or_default();
        line.worst = line.worst.max(level);
        let mut text = message_text(e);
        if let Some(w) = p.word {
            text = crate::tc("LyricsTable", "", "{0}：{1}")
                .replace("{0}", &tv("第 {0} 個").replace("{0}", &(w + 1).to_string()))
                .replace("{1}", &text);
            let u = line.units.entry(w).or_default();
            *u = (*u).max(level);
        }
        line.tips.push(text);
    }
    out
}

/// 狀態列的計數（錯誤, 警告）。
#[must_use]
pub fn counts(entries: &[Entry]) -> (usize, usize) {
    (
        entries
            .iter()
            .filter(|e| e.diag.severity == Severity::Error)
            .count(),
        entries
            .iter()
            .filter(|e| e.diag.severity == Severity::Warning)
            .count(),
    )
}

/// 狀態列的字（「錯 1／警 2」）。
#[must_use]
pub fn counts_text(entries: &[Entry]) -> String {
    let (e, w) = counts(entries);
    tv("錯 {0}／警 {1}")
        .replace("{0}", &e.to_string())
        .replace("{1}", &w.to_string())
}

/// 複製的字（嚴重度、位置、訊息，tab 分隔；空的不寫）。
#[must_use]
pub fn copy_text(e: &Entry) -> String {
    [
        severity_text(e.diag.severity),
        place_text(e),
        message_text(e),
    ]
    .into_iter()
    .filter(|x| !x.is_empty())
    .collect::<Vec<_>>()
    .join("\t")
}

/// 舊檔的臨時記號（`[legacy] space_markers`＋`boundary_marker`；settings §8.5 的預設是 ◆、■、➡；Qt 版 `legacy_markers`）。
#[must_use]
pub fn legacy_markers(spaces: Option<&Value>, boundary: Option<&Value>) -> Vec<char> {
    let mut out: Vec<char> = match spaces {
        Some(Value::List(v)) => v
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) => s.chars().next(),
                _ => None,
            })
            .collect(),
        _ => vec!['◆', '■'],
    };
    let b = match boundary {
        Some(Value::Str(s)) => s.chars().next().unwrap_or('➡'),
        _ => '➡',
    };
    if !out.contains(&b) {
        out.push(b);
    }
    out
}

/// 把 `[reminders] <鍵>` 寫成 never：回錯誤代碼，或 None＝沒有程式設定資料夾。
pub type SaveReminder = Rc<dyn Fn(&str) -> Option<Result<(), String>>>;

/// 清單換了：（計數的字, 有沒有顯示的項目, 能不能不再顯示, 能不能略過）。
pub type Updated = Rc<dyn Fn(&str, bool, bool, bool)>;

/// 主視窗交給驗證面板的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: crate::studio_tidy::WithSession,
    /// 設定值（全域疊上這份專案的覆寫）
    pub setting: crate::studio_tidy::Setting,
    /// 把 `[reminders] <鍵>` 寫成 never（經設定模組）；回錯誤代碼或 None＝沒有程式設定資料夾
    pub save_reminder: SaveReminder,
    pub audio_ms: Rc<dyn Fn() -> Option<i64>>,
    /// 打點模式中（跳至照舊選單位，不選讀音的某一段）
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 打點中（播放中）：不重跑，停下來時補跑
    pub busy: Rc<dyn Fn() -> bool>,
    /// 跳到一站，和點選同一條路：藏起來的軌先顯示、打點模式中移打點游標
    pub go: Rc<dyn Fn(Selection)>,
    /// 選取換了：歌詞表、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    pub status: Rc<dyn Fn(&str)>,
    /// 執行一個指令（快速修正；和按選單同一條路）
    pub command: Rc<dyn Fn(&str)>,
    /// 篩選的勾選（照 [`FILTERS`] 的順序）
    pub filters: Rc<dyn Fn() -> [bool; 4]>,
    /// 標在歌詞表上的問題換了（[`table_problems`]）
    pub marked: Rc<dyn Fn(crate::studio_table::Problems)>,
    /// 清單換了：狀態列的計數、指令能不能按交給主視窗（計數的字, 有沒有顯示的項目, 能不能不再顯示, 能不能略過）
    pub updated: Updated,
}

/// 右欄的第幾頁是驗證（屬性 0、讀音 1、翻譯 2、驗證 3）。
pub const TAB: i32 = 3;

/// 驗證分頁（主視窗一個）。
pub struct Panel {
    host: Host,
    ui: slint::Weak<crate::StudioWindow>,
    /// 捲到某一列的次數（每次加一，畫面才捲）
    scrolls: std::cell::Cell<i32>,
    entries: RefCell<Vec<Entry>>,
    /// 畫面上的列對到 `entries` 的第幾項
    shown: RefCell<Vec<usize>>,
    current: RefCell<Option<usize>>,
    revision: RefCell<Option<u64>>,
    pending: RefCell<bool>,
    timer: slint::Timer,
}

impl Panel {
    /// 接到主視窗右欄的驗證分頁（[`Panel::show`] 才切到這一頁）。
    pub fn new(host: Host, ui: &crate::StudioWindow) -> Result<Rc<Panel>, slint::PlatformError> {
        let g = ui.global::<crate::StudioValidationTab>();
        texts(&g);
        let panel = Rc::new(Panel {
            host,
            ui: ui.as_weak(),
            scrolls: std::cell::Cell::new(0),
            entries: RefCell::default(),
            shown: RefCell::default(),
            current: RefCell::default(),
            revision: RefCell::default(),
            pending: RefCell::default(),
            timer: slint::Timer::default(),
        });
        let w = Rc::downgrade(&panel);
        g.on_row_clicked(move |i| {
            if let (Some(p), Ok(i)) = (w.upgrade(), usize::try_from(i)) {
                p.select_row(i);
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_row_activated(move |i| {
            if let (Some(p), Ok(i)) = (w.upgrade(), usize::try_from(i)) {
                p.select_row(i);
                p.goto();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_goto(move || {
            if let Some(p) = w.upgrade() {
                p.goto();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_step(move |d| {
            if let Some(p) = w.upgrade() {
                p.step(d);
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_fix(move || {
            if let Some(p) = w.upgrade() {
                p.quick_fix();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_copy(move || {
            if let Some(p) = w.upgrade() {
                p.copy();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_dont_show(move || {
            if let Some(p) = w.upgrade() {
                p.dont_show();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_skip(move || {
            if let Some(p) = w.upgrade() {
                p.skip();
            }
        });
        Ok(panel)
    }

    /// 對主視窗的驗證分頁做一件事（主視窗已經關掉＝什麼都不做）。
    fn tab<R: Default>(&self, f: impl FnOnce(crate::StudioValidationTab<'_>) -> R) -> R {
        self.ui
            .upgrade()
            .map(|ui| f(ui.global::<crate::StudioValidationTab>()))
            .unwrap_or_default()
    }

    /// 顯示＝右欄切到驗證這一頁（狀態列的計數、「檢視 ▸ 面板 ▸ 驗證」）。
    pub fn show(&self) {
        if let Some(ui) = self.ui.upgrade() {
            if ui.get_va_bottom() {
                ui.set_va_shown(true);
            } else {
                ui.set_side_tab(TAB);
            }
        }
    }

    /// 收起＝右欄正在驗證這一頁時回到屬性頁；校對工作區（清單在時間軸下面）收起下面那一條。
    pub fn hide(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.get_va_bottom() {
            ui.set_va_shown(false);
        } else if ui.get_side_tab() == TAB {
            ui.set_side_tab(0);
        }
    }

    /// 檢視 ▸ 面板 ▸ 驗證：在右欄＝換到這一頁（同點分頁）；在時間軸下面＝開關那一條。回傳之後開著沒。
    pub fn panel_command(&self) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        if ui.get_va_bottom() && ui.get_va_shown() {
            self.hide();
            false
        } else {
            self.show();
            true
        }
    }

    /// 換了一份文件：重跑。
    pub fn new_document(&self) {
        *self.current.borrow_mut() = None;
        self.refresh();
    }

    /// 文件改了：修訂號變了才在 [`DEBOUNCE_MS`] 之後重跑（連續的改動合併成一次）。
    pub fn changed(self: &Rc<Self>) {
        let mut rev = None;
        (self.host.with_session)(&mut |s| rev = Some(s.revision()));
        if rev.is_none() || rev == *self.revision.borrow() {
            return;
        }
        let w = Rc::downgrade(self);
        self.timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(DEBOUNCE_MS),
            move || {
                if let Some(p) = w.upgrade() {
                    p.refresh();
                }
            },
        );
    }

    /// 停下來了（離開打點中）：延後的重跑補上。
    pub fn settled(&self) {
        if self.pending.replace(false) {
            self.refresh();
        }
    }

    fn options(&self, s: &Session) -> Options {
        let get = |path: &[&str]| (self.host.setting)(s, path);
        let per_code = match get(&["limits", "diagnostics_per_code"]) {
            Some(Value::Int(n)) if n > 0 => usize::try_from(n).unwrap_or(200),
            _ => 200,
        };
        let stall = match get(&["reminders", "stall_autofill"]) {
            Some(Value::Str(v)) if v == "never" => None,
            _ => {
                let gap = match get(&["timing", "stall_autofill_detect_gap_ms"]) {
                    Some(Value::Int(n)) => n,
                    _ => 200,
                };
                Some((
                    crate::studio_tidy::stall_options(|k| get(&["timing", k])),
                    gap,
                ))
            }
        };
        let cap_ms = match get(&["timing", "last_word_cap_ms"]) {
            Some(Value::Int(n)) => n,
            _ => 0,
        };
        Options {
            duration_ms: (self.host.audio_ms)(),
            cap_ms,
            per_code,
            stall,
            markers: legacy_markers(
                get(&["legacy", "space_markers"]).as_ref(),
                get(&["legacy", "boundary_marker"]).as_ref(),
            ),
        }
    }

    /// 立即驗證全曲（播放中打點時延後到停下來）。
    pub fn refresh(&self) {
        if (self.host.busy)() {
            *self.pending.borrow_mut() = true;
            return;
        }
        self.timer.stop();
        let mut got = None;
        let had = (self.host.with_session)(&mut |s| {
            let o = self.options(s);
            got = Some((s.revision(), collect(s, &o)));
        });
        let (rev, entries) = if had {
            got.unwrap_or_default()
        } else {
            (0, Vec::new())
        };
        // 目前那一項：照代碼與位置找回來
        let cur = self
            .current_entry()
            .map(|e| (e.diag.code.clone(), e.diag.at.clone()));
        *self.entries.borrow_mut() = entries;
        *self.revision.borrow_mut() = had.then_some(rev);
        *self.current.borrow_mut() = cur.and_then(|(c, at)| {
            self.entries
                .borrow()
                .iter()
                .position(|e| e.diag.code == c && e.diag.at == at)
        });
        self.fill();
    }

    /// 照篩選換畫面上的列。
    pub fn fill(&self) {
        let on = (self.host.filters)();
        let entries = self.entries.borrow();
        let shown: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| on[rank(e.diag.severity)])
            .map(|(i, _)| i)
            .collect();
        let cur = *self.current.borrow();
        let rows: Vec<crate::ValidationRow> = shown
            .iter()
            .map(|&i| {
                let e = &entries[i];
                let src = source_text(e.at());
                crate::ValidationRow {
                    severity: rank(e.diag.severity) as i32,
                    severity_text: severity_text(e.diag.severity).into(),
                    place: place_text(e).into(),
                    // IR 位置和原檔位置都有：原檔位置放在提示（diagnostics §3.4）
                    source: if e.place.as_ref().is_some_and(|p| p.number.is_some()) {
                        src.into()
                    } else {
                        "".into()
                    },
                    message: message_text(e).into(),
                    selected: cur == Some(i),
                }
            })
            .collect();
        let empty = if !shown.is_empty() {
            String::new()
        } else if entries.is_empty() {
            tv("沒有問題")
        } else {
            tv("篩選後沒有項目")
        };
        let cur_row = shown
            .iter()
            .position(|&i| cur == Some(i))
            .and_then(|r| i32::try_from(r).ok())
            .unwrap_or(-1);
        self.tab(|g| {
            g.set_rows(ModelRc::new(VecModel::from(rows)));
            g.set_current_row(cur_row);
            g.set_empty_text(empty.into());
        });
        let counts = counts_text(&entries);
        let has = !shown.is_empty();
        let marks = table_problems(&entries, on);
        drop(entries);
        (self.host.marked)(marks);
        *self.shown.borrow_mut() = shown;
        self.update_buttons();
        let (dont, skip) = self.item_actions();
        (self.host.updated)(&counts, has, dont, skip);
    }

    fn current_entry(&self) -> Option<Entry> {
        let i = (*self.current.borrow())?;
        self.entries.borrow().get(i).cloned()
    }

    /// （能不能不再顯示, 能不能略過）。
    fn item_actions(&self) -> (bool, bool) {
        let e = self.current_entry();
        (
            e.as_ref().is_some_and(|e| {
                e.diag.severity == Severity::Reminder
                    && REMINDER_KEYS.iter().any(|(c, _)| *c == e.diag.code)
            }),
            e.as_ref().is_some_and(|e| e.source == Source::Recognize),
        )
    }

    fn update_buttons(&self) {
        let e = self.current_entry();
        let (dont, skip) = self.item_actions();
        let fix = e
            .as_ref()
            .is_some_and(|e| crate::studio_tidy::quick_fix(&e.diag.code).is_some());
        self.tab(|g| {
            g.set_has_current(e.is_some());
            g.set_can_fix(fix);
            g.set_can_dont_show(dont);
            g.set_can_skip(skip);
        });
    }

    fn select_row(&self, row: usize) {
        let i = self.shown.borrow().get(row).copied();
        if i.is_none() {
            return;
        }
        *self.current.borrow_mut() = i;
        self.fill();
        let seq = self.scrolls.get().wrapping_add(1);
        self.scrolls.set(seq);
        self.tab(|g| {
            g.set_scroll_row(i32::try_from(row).unwrap_or(-1));
            g.set_scroll_seq(seq);
        });
    }

    /// 跳至目前問題：選到那一站。
    pub fn goto(&self) {
        let Some(e) = self.current_entry() else {
            return;
        };
        let tapping = (self.host.tapping)();
        let mut to = None;
        (self.host.with_session)(&mut |s| {
            let Some(p) = e.place.as_ref() else { return };
            let unit = p.word.map_or(Station::Head, Station::Unit);
            to = match p.row.filter(|r| *r < s.row_count()) {
                Some(r) => s.row_view(r).map(|v| {
                    let station = match p.kana {
                        Some(k) if !tapping => Station::Kana(k),
                        _ => unit,
                    };
                    Selection::at(v.track, v.line, station)
                }),
                // 在隱藏的軌上：跳過去時先把那條軌勾回來（studio-ui §1.9）
                None => p
                    .track_id
                    .zip(p.line_id)
                    .filter(|(t, _)| s.hidden_tracks().contains(t))
                    .map(|(t, l)| Selection::at(t, l, unit)),
            };
        });
        self.go(to);
    }

    /// 跳到那一站；那一行不在歌詞表上時在狀態列說明。回有沒有跳過去。
    fn go(&self, to: Option<Selection>) -> bool {
        match to {
            Some(sel) => (self.host.go)(sel),
            None => (self.host.status)(&tv("此位置目前不在歌詞表上，無法跳至。")),
        }
        to.is_some()
    }

    /// 下一個（`delta` 1）、上一個（−1）問題；到頭時繞回另一頭。
    pub fn step(&self, delta: i32) {
        let n = self.shown.borrow().len();
        if n == 0 {
            return;
        }
        let cur = *self.current.borrow();
        let at = cur.and_then(|c| self.shown.borrow().iter().position(|&i| i == c));
        let n = i64::try_from(n).unwrap_or(1);
        let next = match at {
            Some(k) => (i64::try_from(k).unwrap_or(0) + i64::from(delta)).rem_euclid(n),
            None if delta > 0 => 0,
            None => n - 1,
        };
        self.select_row(usize::try_from(next).unwrap_or(0));
        self.goto();
    }

    /// 右鍵 S14：選到畫面上的第 `row` 列，回（快速修正 ▸ 的內容, 能不能不再顯示, 能不能略過）。
    /// 辨識的建議先定位到那一行（同 Qt 版：移到軌 ▸ 照選到的行列出能搬去的軌）。
    pub fn context_at(&self, row: usize) -> (Vec<Fix>, bool, bool) {
        self.select_row(row);
        let e = self.current_entry();
        let list = e.as_ref().map(fixes).unwrap_or_default();
        if e.is_some_and(|e| e.source == Source::Recognize) {
            self.goto();
        }
        let (dont, skip) = self.item_actions();
        (list, dont, skip)
    }

    /// 執行快速修正 ▸ 的一項。指令在這裡叫；清除此字讀音的時間（不是選單列的指令）與移到軌 ▸ 這裡只定位，
    /// 回 true 時由主視窗接著交給讀音、軌那一塊。
    pub fn run_fix(&self, fix: &Fix) -> bool {
        match fix {
            Fix::Command(id) => {
                self.goto();
                if *id == "tools.conventions.recognize" {
                    // 預覽打開時定位到這一行
                    crate::studio_recog_results::focus_next(
                        self.current_entry().and_then(|e| e.line_id()),
                    );
                }
                (self.host.command)(id);
                true
            }
            Fix::ClearUnitReadingTimes => self.goto_unit(),
            Fix::MoveToTrack => {
                self.goto();
                true
            }
        }
    }

    /// 選到目前問題的那個單位（不選讀音段；「清除此字讀音的時間」用，Qt 版 `goto_unit`）。回有沒有選到。
    fn goto_unit(&self) -> bool {
        let Some(p) = self.current_entry().and_then(|e| e.place) else {
            return false;
        };
        let Some(w) = p.word else { return false };
        let mut to = None;
        (self.host.with_session)(&mut |s| {
            to = p
                .row
                .filter(|r| *r < s.row_count())
                .and_then(|r| s.row_view(r))
                .map(|v| Selection::at(v.track, v.line, Station::Unit(w)));
        });
        self.go(to)
    }

    /// 快速修正：先跳到那裡，再執行對應的指令（都先預覽）。
    pub fn quick_fix(&self) {
        let Some(e) = self.current_entry() else {
            return;
        };
        let Some(id) = crate::studio_tidy::quick_fix(&e.diag.code) else {
            return;
        };
        self.goto();
        (self.host.command)(id);
    }

    pub fn copy(&self) {
        if let Some(e) = self.current_entry() {
            let text = copy_text(&e);
            println!("驗證：複製「{text}」");
            if !crate::shell::set_clipboard_text(&text) {
                (self.host.status)(&crate::tc("Welcome", "", "沒有複製到剪貼簿。"));
            }
        }
    }

    /// 此類提醒不再顯示：`[reminders]` 的那一項設成 never（「工具 ▸ 重設所有提醒」改回）。
    pub fn dont_show(&self) {
        let Some(e) = self.current_entry() else {
            return;
        };
        let Some((_, key)) = REMINDER_KEYS.iter().find(|(c, _)| *c == e.diag.code) else {
            return;
        };
        if e.diag.severity != Severity::Reminder {
            return;
        }
        match (self.host.save_reminder)(key) {
            None => (self.host.status)(&tv("找不到程式設定資料夾：無法記住。")),
            Some(Err(code)) => {
                (self.host.status)(&tv("設定未能儲存（{0}）。").replace("{0}", &code))
            }
            Some(Ok(())) => {
                (self.host.status)(&tv(
                    "這一類提醒不再顯示（「工具 ▸ 重設所有提醒」可以改回）。",
                ));
                self.refresh();
            }
        }
    }

    /// 略過這一項：只用在辨識的建議；一個復原步驟、存進專案（studio-ui §1.9）。
    pub fn skip(&self) {
        let Some(e) = self.current_entry() else {
            return;
        };
        let Some(line) = e.line_id().filter(|_| e.source == Source::Recognize) else {
            return;
        };
        let mut done = false;
        (self.host.with_session)(&mut |s| {
            done = s.skip_suggestion(&e.diag.code, line).is_some();
        });
        if done {
            (self.host.changed)();
        }
        self.refresh();
    }

    /// 現在的清單（測試與主視窗用）。
    #[must_use]
    pub fn entries(&self) -> Vec<Entry> {
        self.entries.borrow().clone()
    }

    /// 測試指令（`studio --command`）：`validation.dump`（印出每一列）、`validation.row:<第幾列>`、`validation.fix`、
    /// `validation.copy`、`validation.dontShow`、`validation.skip`。回 false＝不是這一塊的。
    pub fn test_command(&self, cmd: &str) -> bool {
        let Some(rest) = cmd.strip_prefix("validation.") else {
            return false;
        };
        if let Some(n) = rest.strip_prefix("row:") {
            match n.parse::<usize>() {
                Ok(n) => self.select_row(n),
                Err(_) => println!("測試：驗證面板看不懂 {cmd}"),
            }
            return true;
        }
        match rest {
            "dump" => {
                let entries = self.entries.borrow();
                let cur = *self.current.borrow();
                for &i in self.shown.borrow().iter() {
                    let e = &entries[i];
                    println!(
                        "測試：驗證 {}｜{}｜{}｜{}｜{}{}",
                        e.diag.code,
                        severity_text(e.diag.severity),
                        place_text(e),
                        message_text(e),
                        match e.source {
                            Source::Read => "讀檔",
                            Source::Check => "檢查",
                            Source::Recognize => "辨識",
                        },
                        if cur == Some(i) { "｜目前" } else { "" }
                    );
                }
                println!(
                    "測試：驗證 共 {} 項、顯示 {} 列、「{}」",
                    entries.len(),
                    self.shown.borrow().len(),
                    self.tab(|g| g.get_empty_text().to_string())
                );
            }
            "fix" => self.quick_fix(),
            "copy" => self.copy(),
            "dontShow" => self.dont_show(),
            "skip" => self.skip(),
            _ => println!("測試：驗證面板看不懂 {cmd}"),
        }
        true
    }
}

/// 「清除此字讀音的時間」（只從快速修正叫，不在選單列；讀音那一塊照這個 ID 開影響預覽）。
pub const CLEAR_UNIT_READING_TIMES: &str = "lyric.reading.clearUnitTimes";

/// 快速修正 ▸ 的一項（Qt 版 `build_context_menu`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// 照診斷代碼的那個指令（`studio_tidy::QUICK_FIX`；依慣例辨識也是這一種）
    Command(&'static str),
    /// 清除此字讀音的時間（讀音的時間落在這個字的範圍外）
    ClearUnitReadingTimes,
    /// 移到軌 ▸（同時歌詞的建議；裡面的軌由主視窗照選到的行列）
    MoveToTrack,
}

/// 這一項的快速修正（Qt 版同樣的判斷）：照診斷代碼的指令；讀音的時間早於這個字／晚於下一個時間＝清除此字讀音的時間
/// （要指到單位）；辨識的建議＝同時歌詞的移到軌 ▸，其他的依慣例辨識。
#[must_use]
pub fn fixes(e: &Entry) -> Vec<Fix> {
    let mut out = Vec::new();
    if let Some(id) = crate::studio_tidy::quick_fix(&e.diag.code) {
        out.push(Fix::Command(id));
    }
    if matches!(
        e.diag.code.as_str(),
        "reading.time_before_base" | "reading.after_next_tag"
    ) && e.place.as_ref().is_some_and(|p| p.word.is_some())
    {
        out.push(Fix::ClearUnitReadingTimes);
    }
    if e.source == Source::Recognize {
        if e.diag.code == "recognize.suggest_simultaneous" {
            out.push(Fix::MoveToTrack);
        } else {
            out.push(Fix::Command("tools.conventions.recognize"));
        }
    }
    out
}

/// 分頁上固定的字（欄名、按鈕）。
fn texts(win: &crate::StudioValidationTab<'_>) {
    win.set_title(tv("驗證").into());
    win.set_close_text(crate::tc("Document", "", "關閉").into());
    win.set_headers(ModelRc::new(VecModel::from(
        ["嚴重度", "位置", "訊息"]
            .iter()
            .map(|h| slint::SharedString::from(tv(h)))
            .collect::<Vec<_>>(),
    )));
    let p = crate::plain;
    win.set_goto_text(
        p(&crate::tc(
            "Menu",
            "tools.validate.goto",
            "跳至目前問題(&G)",
        ))
        .into(),
    );
    win.set_fix_text(p(&tv("快速修正(&Q)")).into());
    win.set_copy_text(p(&tv("複製(&C)")).into());
    win.set_dont_show_text(
        p(&crate::tc(
            "Menu",
            "tools.validate.dontShow",
            "此類提醒不再顯示(&D)",
        ))
        .into(),
    );
    win.set_skip_text(p(&crate::tc("Menu", "tools.validate.skip", "略過這一項(&S)")).into());
}

/// ui-shots 用的面板：字、樣本列（選第 1 列）都填好、跳至與快速修正可以按。
pub fn shot_panel() -> Result<crate::StudioValidationPanel, slint::PlatformError> {
    let win = crate::StudioValidationPanel::new()?;
    win.set_window_title(tv("驗證").into());
    shot_tab(&win.global::<crate::StudioValidationTab>());
    Ok(win)
}

/// ui-shots 用：分頁的字、樣本列（選第 1 列）都填好、跳至與快速修正可以按（獨立視窗與主視窗右欄共用）。
pub fn shot_tab(g: &crate::StudioValidationTab<'_>) {
    texts(g);
    g.set_rows(ModelRc::new(VecModel::from(sample_rows())));
    g.set_current_row(0);
    g.set_has_current(true);
    g.set_can_fix(true);
}

/// 給 ui-shots 的樣本列（不經核心）。
#[must_use]
pub fn sample_rows() -> Vec<crate::ValidationRow> {
    use karastella_core::diag::ArgValue;
    let row = |sev: i32, s: &str, place: &str, msg: &str, args: &[(&str, &str)], sel: bool| {
        let args = args
            .iter()
            .map(|(k, v)| ((*k).to_string(), ArgValue::from(*v)))
            .collect();
        crate::ValidationRow {
            severity: sev,
            severity_text: tv(s).into(),
            place: place.into(),
            source: "".into(),
            message: crate::codes::code_text(msg, &args).into(),
            selected: sel,
        }
    };
    vec![
        row(
            1,
            "警告",
            &(tv("第 {0} 行").replace("{0}", "3") + &tv("第 {0} 個").replace("{0}", "4")),
            "time.non_monotonic",
            &[("time", "00:02.000"), ("prev", "00:03.000")],
            true,
        ),
        row(
            1,
            "警告",
            &(tv("第 {0} 行").replace("{0}", "5") + &tv("第 {0} 個").replace("{0}", "2")),
            "time.zero_gap",
            &[("time", "00:07.000")],
            false,
        ),
        row(
            3,
            "提醒",
            &tv("第 {0} 行").replace("{0}", "8"),
            "stall.untagged",
            &[],
            false,
        ),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn session(text: &str) -> Session {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::plugins::host::{Host as PluginHost, NoCalls};
        let calls = NoCalls;
        let host = PluginHost::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &karastella_core::settings::Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    /// 歌詞表上標的：逆序的那個單位、行的說明；關掉「警告」的篩選就不標；讀檔的診斷不標。
    #[test]
    fn problems_on_the_table_follow_the_filters() {
        let o = Options {
            per_code: 200,
            ..Options::default()
        };
        let s = session("[00:03.00]<00:03.00>あ<00:02.00>い<00:04.00>\n");
        let got = collect(&s, &o);
        let m = table_problems(&got, [true; 4]);
        assert_eq!(m.len(), 1, "{m:?}");
        let p = m.values().next().unwrap();
        assert_eq!((p.worst, p.units.get(&1)), (1, Some(&1)), "{p:?}");
        assert!(!p.tips.is_empty());
        assert!(table_problems(&got, [true, false, true, true]).is_empty());
        let read = session("[00:01.00]<00:01.00>あ<99:99.99>い\n[bad]\n");
        let only_read: Vec<Entry> = collect(&read, &o)
            .into_iter()
            .filter(|e| e.source == Source::Read)
            .collect();
        assert!(table_problems(&only_read, [true; 4]).is_empty());
    }

    #[test]
    fn quick_fixes_follow_the_qt_menu() {
        // 逆序＝修復逆序的指令；讀音的時間晚於下一個時間＝清除此字讀音的時間（樣本同 Qt 版 test_validation_items）
        let o = Options {
            per_code: 200,
            ..Options::default()
        };
        let s = session("[00:03.00]<00:03.00>あ<00:02.00>い<00:04.00>\n");
        let got = collect(&s, &o);
        let e = got
            .iter()
            .find(|e| e.diag.code == "time.non_monotonic")
            .unwrap();
        assert_eq!(fixes(e), vec![Fix::Command("tag.fixOrder")]);
        let s =
            session("[00:01.00]漢<00:01.40>字<00:01.80>です<00:02.20>\n@Ruby1=漢,か[00:05.00]ん\n");
        let got = collect(&s, &o);
        let e = got
            .iter()
            .find(|e| e.diag.code == "reading.after_next_tag")
            .unwrap();
        assert_eq!(fixes(e), vec![Fix::ClearUnitReadingTimes]);
        // 沒有位置的單位時不給
        let mut no_word = e.clone();
        if let Some(p) = no_word.place.as_mut() {
            p.word = None;
        }
        assert!(fixes(&no_word).is_empty());
    }

    #[test]
    fn collect_finds_order_and_zero_gap_and_sorts_by_row() {
        let s = session(
            "[00:01.00]<00:01.00>あ<00:03.00>い<00:02.00>う<00:04.00>\n[00:05.00]<00:05.00>か<00:06.00>き<00:06.00>く<00:07.00>\n",
        );
        let o = Options {
            per_code: 200,
            ..Options::default()
        };
        let got = collect(&s, &o);
        let codes: Vec<&str> = got.iter().map(|e| e.diag.code.as_str()).collect();
        assert!(codes.contains(&"time.non_monotonic"), "{codes:?}");
        assert!(codes.contains(&"time.zero_gap"), "{codes:?}");
        let rows: Vec<Option<usize>> = got
            .iter()
            .map(|e| e.place.as_ref().and_then(|p| p.row))
            .collect();
        let mut sorted = rows.clone();
        sorted.sort_by_key(|r| (r.is_none(), r.unwrap_or(0)));
        assert_eq!(rows, sorted);
        let order = got
            .iter()
            .find(|e| e.diag.code == "time.non_monotonic")
            .unwrap();
        assert!(
            place_text(order).starts_with("第 1 行第 "),
            "{}",
            place_text(order)
        );
        assert!(counts(&got).0 + counts(&got).1 > 0);
    }

    #[test]
    fn legacy_markers_default_and_settings() {
        assert_eq!(legacy_markers(None, None), vec!['◆', '■', '➡']);
        let v = Value::List(vec![Value::Str("●".into())]);
        assert_eq!(
            legacy_markers(Some(&v), Some(&Value::Str("●".into()))),
            vec!['●']
        );
    }
}
