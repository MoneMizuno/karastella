//! 開檔時的辨識結果（studio-ui §2.2「工具 ▸ 慣例 ▸」；Qt 版 `apps/karastella_studio/recognition.py`）。
//! 這裡是一鍵還原與這首記住的設定，都沒有自己的畫面。
//!
//! - **還原開檔時的辨識**（`tools.conventions.revert`）：把所有「和辨識剛做完時一樣」的項目一次還原
//!   （`revert_units` 取 `available` 的、`revert_plan` → `revert_commit`）。**不開影響預覽**（PV-51），
//!   狀態列寫還原幾項、略過幾項；之後被改過的項目算略過、不動它。一步復原。
//! - **這首記住的設定**：`no_split`／`set_no_split(on)` 是「這首不自動分軌」，
//!   `record_report` 是開檔時照紀錄做了什麼（還原幾項、對不回幾項），由主視窗寫進提示列。
//! - 辨識結果清單（`tools.conventions.openResults`、提示列的「檢視…」）、依慣例辨識、
//!   認不出的逐項選分類，三個的畫面在 `studio_recog_results`。

use std::rc::Rc;

use karastella_core::edit::session::{
    RecognitionStatus, RecordReport, RevertRefusal, Session, UnitState,
};

use crate::studio_transform::plain;

/// 「工具 ▸ 慣例 ▸」的指令。
pub const IDS: &[&str] = &[
    "tools.conventions.recognize",
    "tools.conventions.revert",
    "tools.conventions.openResults",
    "tools.conventions.roles",
];

fn t(s: &str) -> String {
    plain(crate::tc("Recognition", "", s))
}

/// 指令能不能用：有開著的文件、不在打點模式。沒有辨識結果時也不停用，按了在狀態列寫原因（studio-ui §3.1；同 Qt 版）。
#[must_use]
pub fn enabled(id: &str, has_session: bool, tapping: bool) -> bool {
    IDS.contains(&id) && has_session && !tapping
}

/// 做不了的原因。
#[must_use]
pub fn refusal_text(r: RevertRefusal) -> String {
    match r {
        RevertRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        RevertRefusal::NoResult => t("此文件沒有開檔時的辨識結果（新文件，或專案中未儲存）。"),
        RevertRefusal::Nothing => t("沒有可還原的辨識（均已還原，或之後已被修改）。"),
        RevertRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 辨識結果在不在（提示列與可用狀態都看它）。
#[must_use]
pub fn status_text(s: RecognitionStatus) -> String {
    match s {
        RecognitionStatus::Ready => String::new(),
        RecognitionStatus::None => t("此文件沒有開檔時的辨識結果（新文件，或專案中未儲存）。"),
        RecognitionStatus::Mismatch => {
            t("專案儲存的辨識結果與目前的辨識設定或程式版本不一致，無法逐項還原。")
        }
    }
}

/// 一項的狀態（清單上的「略過」用）。
#[must_use]
pub fn state_text(s: UnitState) -> String {
    match s {
        UnitState::Recognized => String::new(),
        UnitState::Reverted => t("已經還原（可以重新套用）"),
        UnitState::Edited => t("略過（之後已被修改）"),
    }
}

/// 開檔時照紀錄做了什麼（主視窗寫進提示列）。`roles`：記住的角色（`Some(true)` 套上了、`Some(false)` 套不上、
/// `None` 沒記）。都沒有時空字串。
/// 句子照 Qt 版 `document.py` 的 `record_text`（情境 `Document`），這樣譯文沿用 Qt 的 .ts。
#[must_use]
pub fn report_text(r: &RecordReport, roles: Option<bool>) -> String {
    let td = |x: &str| plain(crate::tc("Document", "", x));
    let mut parts = Vec::new();
    match roles {
        Some(true) => parts.push(td("依這首記住的設定：依指定的角色分軌。")),
        Some(false) => parts.push(td(
            "這首歌記住的角色無法套用（分組與記住時不同），已改依辨識結果。",
        )),
        None => {}
    }
    if r.no_split {
        parts.push(td("依這首記住的設定：不自動分軌。"));
    }
    if r.applied > 0 || r.unmatched > 0 {
        parts.push(if r.unmatched > 0 {
            td("已依這首記住的設定還原 {0} 項；{1} 項無法對應，已略過。")
                .replace("{0}", &r.applied.to_string())
                .replace("{1}", &r.unmatched.to_string())
        } else {
            td("已依這首記住的設定還原 {0} 項。").replace("{0}", &r.applied.to_string())
        });
    }
    parts.join(" ")
}

/// 有改動的項目有幾項（附帶的、一個 cue 裡的各行不另算；Qt 版 `_changes`）。
#[must_use]
pub fn count_changes(s: &Session, items: &[usize]) -> usize {
    use karastella_core::edit::session::{ItemRole, item_role};
    use karastella_core::recognize::Item;
    let all = &s.recognition().items;
    items
        .iter()
        .filter_map(|&i| all.get(i))
        .filter(|x| item_role(x) == ItemRole::Change && !matches!(x, Item::CueLine { .. }))
        .count()
}

/// 一鍵還原之後狀態列的字。
#[must_use]
pub fn reverted_text(done: usize, skipped: usize) -> String {
    t("已還原 {0} 項、略過 {1} 項（之後已被修改）。")
        .replace("{0}", &done.to_string())
        .replace("{1}", &skipped.to_string())
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 主視窗交給辨識結果的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 打點模式中
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 文件改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 還原之後的提示列（附「檢視…」；同 Qt 版）
    pub prompt: Rc<dyn Fn(&str)>,
}

/// 照目前的狀態整份重寫這首記住的設定（`records/lyrics.json`；要設定資料夾的寫入能力，所以由主視窗交進來，通常是 [`remember`]）。
/// 「從紀錄中移除」與「這首不自動分軌」都走它。
pub type Forget = Rc<dyn Fn(&Session) -> Result<(), String>>;

/// 照目前的狀態整份重寫這首記住的設定（Qt 版 `recognition.remember`）：沒有要記的就拿掉那一筆；
/// 新文件（沒有紀錄的鍵）時什麼都不做。寫不進去時回要寫在狀態列的那一句。
pub fn remember(dir: &karastella_core::sandbox::ConfigDir, s: &Session) -> Result<(), String> {
    use karastella_core::settings::files::{RecordKind, put_record, remove_record};
    let Some(key) = s.song_record_key() else {
        return Ok(());
    };
    let rec = s.song_record();
    let now = std::time::SystemTime::now();
    let done = if rec.is_empty() {
        remove_record(dir, RecordKind::Lyrics, &key, now)
    } else {
        put_record(dir, RecordKind::Lyrics, key, rec.to_value(), now)
    };
    done.map_err(|e| {
        plain(crate::tc(
            "Recognition",
            "",
            "這首記住的設定未能儲存（{0}）。",
        ))
        .replace("{0}", &e.diagnostic().code)
    })
}

/// 辨識結果的指令。
pub struct Recog {
    host: Host,
    /// 主視窗接上才能「從紀錄中移除」
    forget: std::cell::RefCell<Option<Forget>>,
    /// 開著的辨識結果
    results: std::cell::RefCell<Option<Rc<crate::studio_recog_results::Dialog>>>,
    /// 開著的指定每組的角色
    roles: std::cell::RefCell<Option<Rc<crate::studio_roles::Dialog>>>,
    /// 跳至某一行（辨識結果按兩下；主視窗接上）
    jump: std::cell::RefCell<Option<crate::studio_recog_results::Jump>>,
    /// 依慣例辨識用的辨識設定（和開檔時同一份；主視窗接上，每次照設定檔現值）
    convention_opts:
        std::cell::RefCell<Option<Rc<dyn Fn() -> karastella_core::recognize::Options>>>,
}

impl Recog {
    #[must_use]
    pub fn new(host: Host) -> Rc<Recog> {
        Rc::new(Recog {
            host,
            forget: std::cell::RefCell::new(None),
            results: std::cell::RefCell::new(None),
            roles: std::cell::RefCell::new(None),
            jump: std::cell::RefCell::new(None),
            convention_opts: std::cell::RefCell::new(None),
        })
    }

    /// 接上依慣例辨識用的辨識設定（主視窗照設定檔算）。
    pub fn enable_convention(&self, f: Rc<dyn Fn() -> karastella_core::recognize::Options>) {
        *self.convention_opts.borrow_mut() = Some(f);
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 開檔時的辨識結果在不在（給可用清單與提示列）。
    #[must_use]
    pub fn status(&self) -> RecognitionStatus {
        let mut out = RecognitionStatus::None;
        (self.host.with_session)(&mut |s: &mut Session| out = s.recognition_status());
        out
    }

    /// 這首不自動分軌（這首記住的設定）。
    #[must_use]
    pub fn no_split(&self) -> bool {
        let mut out = false;
        (self.host.with_session)(&mut |s: &mut Session| out = s.no_split());
        out
    }

    /// 切換「這首不自動分軌」（存在這首記住的設定，下次開檔照它）。
    pub fn set_no_split(self: &Rc<Self>, on: bool) {
        let mut done = false;
        (self.host.with_session)(&mut |s: &mut Session| {
            s.set_no_split(on);
            done = true;
        });
        // 記進這首記住的設定（主視窗沒接上時只改這次的狀態）
        let f = self.forget.borrow().clone();
        if done && let Some(f) = f {
            let mut out = None;
            (self.host.with_session)(&mut |s: &mut Session| out = Some(f(s)));
            if let Some(Err(e)) = out {
                self.say(&e);
                return;
            }
        }
        if done {
            self.say(&if on {
                t("這首下次開檔不自動分軌。")
            } else {
                t("這首下次開檔時將依設定自動分軌。")
            });
        }
    }

    /// 接上「從紀錄中移除」（主視窗接線時呼叫一次。沒接的話按鈕不該出現）。
    pub fn enable_forget(&self, f: Forget) {
        *self.forget.borrow_mut() = Some(f);
    }

    /// 接上「跳至某一行」（辨識結果按兩下一項；主視窗接線時呼叫一次）。
    pub fn enable_jump(&self, j: crate::studio_recog_results::Jump) {
        *self.jump.borrow_mut() = Some(j);
    }

    /// 能不能「從紀錄中移除」（主視窗決定要不要畫那個按鈕）。
    #[must_use]
    pub fn can_forget(&self) -> bool {
        self.forget.borrow().is_some()
    }

    /// 提示列的「從紀錄中移除」（Qt 版 `forget_unmatched`）：對不回的項目從這首記住的設定拿掉——照目前的狀態整份重寫
    /// （沒有要記的就拿掉那一筆）。
    pub fn forget_record(self: &Rc<Self>) {
        let f = self.forget.borrow().clone();
        let Some(f) = f else {
            self.say(&t("目前版本無法變更紀錄。"));
            return;
        };
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| out = Some(f(s)));
        match out {
            Some(Ok(())) => self.say(&t("無法對應的項目已從此曲記住的設定中移除。")),
            Some(Err(e)) => self.say(&e),
            None => {}
        }
    }

    /// 測試用：開著的辨識結果對話框的掛鉤（`recog.*`；見 [`crate::studio_recog_results::Dialog::test_command`]）。
    pub fn test_command(&self, cmd: &str) -> bool {
        if cmd.starts_with("roles.") {
            let d = self.roles.borrow().clone();
            return match d {
                Some(d) => d.test_command(cmd),
                None => {
                    println!("測試：指定角色沒開著");
                    true
                }
            };
        }
        let d = self.results.borrow().clone();
        match d {
            Some(d) => d.test_command(cmd),
            None => {
                println!("測試：辨識結果沒開著");
                true
            }
        }
    }

    /// 開檔時照紀錄做了什麼（主視窗開檔後寫進提示列）。
    #[must_use]
    pub fn report(&self) -> Option<RecordReport> {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| out = s.record_report());
        out
    }

    /// 開辨識結果、依慣例辨識或指定角色之前，把開著的那幾個關掉（它們不是強制回應：舊的還能按，會拿舊的勾選套到新的結果上）。
    fn close_open_dialogs(&self) {
        if let Some(d) = self.results.borrow_mut().take() {
            let _ = crate::window_stack::hide(&d.dlg);
        }
        if let Some(d) = self.roles.borrow_mut().take() {
            let _ = crate::window_stack::hide(&d.dlg);
        }
    }

    /// 分派一個指令；不是這個模組的回 false。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if id == "tools.conventions.recognize" {
            if (self.host.tapping)() {
                return true;
            }
            let opts = self.convention_opts.borrow().as_ref().map_or_else(
                || {
                    let s = karastella_core::settings::Settings::resolve(&[]);
                    let mut o = s.recognize_options();
                    o.budget.time_limit_ms = Some(s.split_time_ms);
                    o
                },
                |f| f(),
            );
            let j = self.jump.borrow().clone();
            self.close_open_dialogs();
            *self.results.borrow_mut() =
                crate::studio_recog_results::open_convention(&self.host, &opts, j);
            return true;
        }
        if id == "tools.conventions.openResults" {
            if (self.host.tapping)() {
                self.say(&t("打點模式中無法還原辨識結果。"));
                return true;
            }
            let (f, j) = (self.forget.borrow().clone(), self.jump.borrow().clone());
            self.close_open_dialogs();
            *self.results.borrow_mut() = crate::studio_recog_results::open(&self.host, f, j);
            return true;
        }
        if id == "tools.conventions.roles" {
            if (self.host.tapping)() {
                self.say(&t("打點模式中無法還原辨識結果。"));
                return true;
            }
            let f = self.forget.borrow().clone();
            self.close_open_dialogs();
            *self.roles.borrow_mut() = crate::studio_roles::open(&self.host, f);
            return true;
        }
        if id != "tools.conventions.revert" {
            return false;
        }
        if (self.host.tapping)() {
            self.say(&t("打點模式中無法還原辨識結果。"));
            return true;
        }
        self.revert_all();
        true
    }

    /// 還原開檔時的辨識：所有「和辨識剛做完時一樣」的項目一次還原，不開預覽。
    fn revert_all(self: &Rc<Self>) {
        // 先看狀態，說法比 refusal 清楚
        let status = self.status();
        if status != RecognitionStatus::Ready {
            self.say(&status_text(status));
            return;
        }
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let edited: Vec<usize> = s
                .revert_units()
                .into_iter()
                .filter(|u| u.state == UnitState::Edited)
                .flat_map(|u| u.items)
                .collect();
            let skipped = count_changes(s, &edited);
            out = Some(
                s.revert_all_plan()
                    .map(|plan| (plan.revision, count_changes(s, &plan.items), skipped)),
            );
        });
        let (rev, done, skipped) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        let mut commit = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            commit = Some(s.revert_commit(rev).map(|_| ()));
        });
        match commit {
            Some(Ok(())) => {
                (self.host.changed)();
                let text = reverted_text(done, skipped);
                self.say(&text);
                (self.host.prompt)(&text);
            }
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn commands_stay_enabled_and_say_why_when_there_is_no_result() {
        for st in [RecognitionStatus::None, RecognitionStatus::Mismatch] {
            assert!(!status_text(st).is_empty(), "{st:?} 要寫明為什麼");
        }
        assert!(
            status_text(RecognitionStatus::Ready).is_empty(),
            "正常的時候不用寫什麼"
        );
        // 沒有結果時也不停用（按了寫原因）；打點模式中、沒有文件時停用
        for id in ["tools.conventions.revert", "tools.conventions.openResults"] {
            assert!(enabled(id, true, false));
            assert!(!enabled(id, true, true));
            assert!(!enabled(id, false, false));
        }
    }

    #[test]
    fn states_and_counts_read_plainly() {
        assert!(
            state_text(UnitState::Recognized).is_empty(),
            "可以還原的不用加字"
        );
        assert!(state_text(UnitState::Edited).contains("略過"));
        assert!(!state_text(UnitState::Reverted).is_empty());
        assert_eq!(
            reverted_text(3, 2),
            "已還原 3 項、略過 2 項（之後已被修改）。"
        );
    }

    #[test]
    fn report_only_lists_what_happened() {
        let none = RecordReport {
            no_split: false,
            applied: 0,
            unmatched: 0,
        };
        assert!(report_text(&none, None).is_empty(), "什麼都沒做時不寫");
        assert!(
            !report_text(&none, Some(true)).is_empty()
                && !report_text(&none, Some(false)).is_empty()
        );
        let all = RecordReport {
            no_split: true,
            applied: 5,
            unmatched: 2,
        };
        let s = report_text(&all, None);
        assert!(s.contains("不自動分軌") && s.contains('5') && s.contains('2'));
        let only = RecordReport {
            no_split: false,
            applied: 4,
            unmatched: 0,
        };
        assert!(
            !report_text(&only, None).contains("無法對應"),
            "都對應到了就不提"
        );
        // 只有對不回的（一項都沒還原）時也要說
        let miss = RecordReport {
            no_split: false,
            applied: 0,
            unmatched: 3,
        };
        assert!(report_text(&miss, None).contains('3'));
    }

    #[test]
    fn forgetting_needs_the_main_window_to_hook_it_up() {
        let r = Recog::new(Host {
            with_session: Rc::new(|_: &mut dyn FnMut(&mut Session)| false),
            tapping: Rc::new(|| false),
            changed: Rc::new(|| {}),
            status: Rc::new(|_: &str| {}),
            prompt: Rc::new(|_: &str| {}),
        });
        assert!(!r.can_forget(), "沒接上時主視窗不該畫那個按鈕");
        r.enable_forget(Rc::new(|_: &Session| Ok(())));
        assert!(r.can_forget());
    }

    #[test]
    fn every_refusal_has_a_sentence() {
        for r in [
            RevertRefusal::ReadOnly,
            RevertRefusal::NoResult,
            RevertRefusal::Nothing,
            RevertRefusal::Stale,
        ] {
            assert!(!refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
    }
}
