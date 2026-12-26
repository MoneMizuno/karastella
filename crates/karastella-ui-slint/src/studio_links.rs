//! Studio Rust 版的「工具 ▸ 修復捷徑…」（tools.repairShortcuts；Qt 版 `apps/karastella_studio/links.py`；
//! sandbox-paths §4 的具名例外；藍圖 `bp-repair-shortcuts`：現況寫在勾選下面一行）。
//!
//! 開始功能表、桌面的 Karastella Studio／Karastella Lyrics 捷徑，與登入時啟動桌面歌詞。勾好、按確定、再確認一次才寫；
//! 只建或刪這五個名字，別人的同名捷徑不動（`karastella_shell::shortcut`）。和 Qt 版一樣只在正式版（程式資料夾裡有
//! `Karastella Studio.exe`）的 Windows 上放進選單。讀寫捷徑、問與告知都經 [`Host`]，測試換成假的。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

/// 捷徑放在哪裡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Menu,
    Desktop,
    Startup,
}

/// 哪一個程式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Studio,
    Lyrics,
}

/// 一個捷徑現在的狀態（目標路徑是顯示用的字串）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Current,
    /// 指向別處的 Karastella 執行檔（舊的位置）：修復時換掉
    Stale(String),
    /// 同名、但不是 {app} 的捷徑：不動
    Other(String),
}

/// 一列：(位置, 程式, 狀態)。
pub type Row = (Place, App, Status);
/// 問「是／否」（標題、內文）。
pub type Ask = Rc<dyn Fn(&str, &str) -> bool>;
/// 告知（標題、內文）。
pub type Tell = Rc<dyn Fn(&str, &str)>;

fn tl(s: &str) -> String {
    crate::tc("Links", "", s)
}

/// 勾選的文字（Qt 版 `row_text`）。
#[must_use]
pub fn row_text(place: Place, app: App) -> String {
    let name = match app {
        App::Studio => {
            karastella_core::brand::english(karastella_core::brand::App::Studio).to_string()
        }
        App::Lyrics => tl("{lyrics}（桌面歌詞）"),
    };
    let f = match place {
        Place::Menu => tl("開始功能表：{0}"),
        Place::Desktop => tl("桌面：{0}"),
        Place::Startup => tl("登入 Windows 時自動啟動 {0}"),
    };
    f.replace("{0}", &name)
}

/// 現況（Qt 版 `status_text`，帶括號；結果訊息用）。
#[must_use]
pub fn status_text(s: &Status) -> String {
    match s {
        Status::Current => tl("（已建立）"),
        Status::Stale(t) => tl("（指向舊的位置：{0}；按「確定」後將修復）").replace("{0}", t),
        Status::Other(t) => {
            tl("（已有同名但不屬於 {app} 的捷徑：{0}；不會變更）").replace("{0}", t)
        }
        Status::Missing => tl("（未建立）"),
    }
}

/// 勾選下面那一行的現況：同一句、去掉頭尾的括號（Qt 版 `status_line`）。
#[must_use]
pub fn status_line(s: &Status) -> String {
    let t = status_text(s);
    let t = t.trim();
    for (a, b) in [('（', '）'), ('(', ')')] {
        if let Some(x) = t.strip_prefix(a).and_then(|x| x.strip_suffix(b)) {
            return x.trim().to_string();
        }
    }
    t.to_string()
}

/// 畫面的色調：0＝一般、1＝舊的位置、2＝別人的（不能勾）。
#[must_use]
pub fn tone(s: &Status) -> i32 {
    match s {
        Status::Stale(_) => 1,
        Status::Other(_) => 2,
        _ => 0,
    }
}

/// 一開始勾不勾：現在有、或是我們舊的（Qt 版同）。
#[must_use]
pub fn initially_checked(s: &Status) -> bool {
    matches!(s, Status::Current | Status::Stale(_))
}

/// 要做的事：[(位置, 程式, 要不要)]。勾了而且不是現在有的、或沒勾而且現在是我們的；別人的不算（Qt 版 `changes`）。
#[must_use]
pub fn changes(before: &[Row], checked: &[bool]) -> Vec<(Place, App, bool)> {
    let mut out = Vec::new();
    for ((place, app, st), &on) in before.iter().zip(checked) {
        if matches!(st, Status::Other(_)) {
            continue;
        }
        if on && *st != Status::Current {
            out.push((*place, *app, true));
        } else if !on && matches!(st, Status::Current | Status::Stale(_)) {
            out.push((*place, *app, false));
        }
    }
    out
}

/// 「要做下面這些事嗎？」（Qt 版 `confirm_text`）。
#[must_use]
pub fn confirm_text(ch: &[(Place, App, bool)]) -> String {
    let lines: Vec<String> = ch
        .iter()
        .map(|(p, a, on)| {
            let verb = if *on { tl("建立") } else { tl("刪除") };
            format!("・{verb}：{}", row_text(*p, *a))
        })
        .collect();
    format!("{}\n\n{}", tl("要執行下列動作嗎？"), lines.join("\n"))
}

/// 主視窗交給對話框的東西（測試換成假的）。
#[derive(Clone)]
pub struct Host {
    /// 五個捷徑現在的狀態；讀不到時回原因
    pub state: Rc<dyn Fn() -> Result<Vec<Row>, String>>,
    /// 套用一個；回傳套用後的狀態
    pub apply: Rc<dyn Fn(Place, App, bool) -> Result<Status, String>>,
    /// 問「是／否」（標題、內文）
    pub ask: Ask,
    /// 告知（標題、內文）
    pub tell: Tell,
}

/// 套用；回傳沒做到的 [(列的文字, 原因)]（Qt 版 `run_changes`）。
pub fn run_changes(host: &Host, ch: &[(Place, App, bool)]) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    for &(p, a, on) in ch {
        match (host.apply)(p, a, on) {
            Err(e) => failed.push((row_text(p, a), e)),
            Ok(s @ Status::Other(_)) => failed.push((row_text(p, a), status_text(&s))),
            Ok(_) => {}
        }
    }
    failed
}

/// 修復捷徑的對話框（主視窗開一個）。
pub struct Links {
    host: Host,
    win: crate::StudioLinksDialog,
    before: RefCell<Vec<Row>>,
    checked: RefCell<Vec<bool>>,
}

impl Links {
    pub fn new(host: Host) -> Result<Rc<Links>, slint::PlatformError> {
        let win = crate::StudioLinksDialog::new()?;
        let p = crate::plain;
        win.set_window_title(tl("修復捷徑").into());
        win.set_note(
            tl("請勾選需要的捷徑；取消勾選會刪除既有的捷徑。按「確定」後，將再次列出要執行的動作。僅會建立或刪除 {app} 本身的捷徑。")
                .into(),
        );
        win.set_ok_text(p(&crate::tc("Options", "", "確定")).into());
        win.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
        let s = Rc::new(Links {
            host,
            win,
            before: RefCell::default(),
            checked: RefCell::default(),
        });
        let w = Rc::downgrade(&s);
        s.win.on_toggled(move |i, on| {
            if let Some(s) = w.upgrade() {
                s.set_checked(i, on);
            }
        });
        let w = Rc::downgrade(&s);
        s.win.on_ok(move || {
            if let Some(s) = w.upgrade() {
                s.ok();
            }
        });
        let w = Rc::downgrade(&s);
        s.win.on_cancel(move || {
            if let Some(s) = w.upgrade() {
                let _ = crate::window_stack::hide(&s.win);
                println!("修復捷徑：取消");
            }
        });
        Ok(s)
    }

    fn fill(&self, rows: Vec<Row>) {
        let model: Vec<crate::LinkRow> = rows
            .iter()
            .map(|(p, a, st)| crate::LinkRow {
                text: row_text(*p, *a).into(),
                status: status_line(st).into(),
                checked: initially_checked(st),
                tone: tone(st),
            })
            .collect();
        *self.checked.borrow_mut() = rows
            .iter()
            .map(|(_, _, st)| initially_checked(st))
            .collect();
        *self.before.borrow_mut() = rows;
        self.win.set_rows(ModelRc::new(VecModel::from(model)));
    }

    /// 開：讀現況、填好、顯示；讀不到時照 Qt 版告知。
    pub fn open(&self) {
        match (self.host.state)() {
            Ok(rows) => {
                self.fill(rows);
                let _ = crate::window_stack::show(&self.win);
                println!("修復捷徑：打開（{} 列）", self.before.borrow().len());
            }
            Err(e) => (self.host.tell)(
                &tl("修復捷徑"),
                &tl("無法讀取捷徑的狀態：{0}").replace("{0}", &e),
            ),
        }
    }

    fn set_checked(&self, i: i32, on: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        let locked = self
            .before
            .borrow()
            .get(i)
            .is_none_or(|(_, _, st)| matches!(st, Status::Other(_)));
        if locked {
            return;
        }
        if let Some(c) = self.checked.borrow_mut().get_mut(i) {
            *c = on;
        }
        let m = self.win.get_rows();
        if let Some(mut r) = m.row_data(i) {
            r.checked = on;
            m.set_row_data(i, r);
        }
    }

    /// 現在勾好的要做哪些事。
    #[must_use]
    pub fn pending(&self) -> Vec<(Place, App, bool)> {
        changes(&self.before.borrow(), &self.checked.borrow())
    }

    /// 確定：關掉 → 沒事就結束 → 再問一次 → 套用 → 告知結果（Qt 版 `Links.open` 的後半）。
    pub fn ok(&self) {
        let _ = crate::window_stack::hide(&self.win);
        let ch = self.pending();
        if ch.is_empty() {
            println!("修復捷徑：沒有要做的事");
            return;
        }
        let title = tl("修復捷徑");
        if !(self.host.ask)(&title, &confirm_text(&ch)) {
            println!("修復捷徑：沒有確認，不動");
            return;
        }
        let failed = run_changes(&self.host, &ch);
        if failed.is_empty() {
            (self.host.tell)(&title, &tl("已依您選取的項目設定捷徑。"));
        } else {
            let body: Vec<String> = failed
                .iter()
                .map(|(row, why)| format!("・{row}：{why}"))
                .collect();
            (self.host.tell)(
                &title,
                &format!("{}\n\n{}", tl("下列項目未能完成："), body.join("\n")),
            );
        }
        println!(
            "修復捷徑：做了 {} 項、沒做到 {} 項",
            ch.len() - failed.len(),
            failed.len()
        );
    }

    /// 測試用：`links.toggle:<列>`、`links.ok`、`links.cancel`、`links.dump`。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(i) = cmd
            .strip_prefix("links.toggle:")
            .and_then(|v| v.parse::<i32>().ok())
        {
            let now = usize::try_from(i)
                .ok()
                .and_then(|k| self.checked.borrow().get(k).copied())
                .unwrap_or(false);
            self.set_checked(i, !now);
        } else if cmd == "links.ok" {
            self.ok();
        } else if cmd == "links.cancel" {
            let _ = crate::window_stack::hide(&self.win);
        } else if cmd == "links.dump" {
            let m = self.win.get_rows();
            for r in m.iter() {
                println!(
                    "測試：修復捷徑 [{}] {}｜{}｜{}",
                    if r.checked { "✓" } else { " " },
                    r.text,
                    r.status,
                    r.tone
                );
            }
            println!("測試：修復捷徑 要做 {:?}", self.pending());
        } else {
            return false;
        }
        true
    }
}

/// 發行資料夾才放進選單：Windows、而且程式資料夾裡有 Studio 的啟動程式（`brand::executable`；Qt 版 `available` 是「有程式資料夾」；
/// Rust 版開發時的程式資料夾是 cargo 的輸出資料夾，沒有那個檔）。
#[must_use]
pub fn available(program_dir: Option<&Path>) -> bool {
    let exe = karastella_core::brand::executable(karastella_core::brand::App::Studio);
    cfg!(windows) && program_dir.is_some_and(|d| d.join(exe).is_file())
}

/// 作業系統的捷徑（`karastella_shell::shortcut`）＋作業系統的訊息框。
#[cfg(windows)]
#[must_use]
pub fn os_host(program_dir: std::path::PathBuf) -> Host {
    use karastella_shell::shortcut as sc;
    fn from_place(p: sc::Place) -> Place {
        match p {
            sc::Place::Menu => Place::Menu,
            sc::Place::Desktop => Place::Desktop,
            sc::Place::Startup => Place::Startup,
        }
    }
    fn from_app(a: sc::App) -> App {
        match a {
            sc::App::Studio => App::Studio,
            sc::App::Lyrics => App::Lyrics,
        }
    }
    fn from_status(s: sc::Status) -> Status {
        match s {
            sc::Status::Missing => Status::Missing,
            sc::Status::Current => Status::Current,
            sc::Status::Stale(p) => Status::Stale(p.display().to_string()),
            sc::Status::Other(p) => Status::Other(p.display().to_string()),
        }
    }
    let (d1, d2) = (program_dir.clone(), program_dir);
    Host {
        state: Rc::new(move || {
            sc::state(&d1)
                .map(|v| {
                    v.into_iter()
                        .map(|(p, a, s)| (from_place(p), from_app(a), from_status(s)))
                        .collect()
                })
                .map_err(|e| format!("{e:?}"))
        }),
        apply: Rc::new(move |p, a, on| {
            let p = match p {
                Place::Menu => sc::Place::Menu,
                Place::Desktop => sc::Place::Desktop,
                Place::Startup => sc::Place::Startup,
            };
            let a = match a {
                App::Studio => sc::App::Studio,
                App::Lyrics => sc::App::Lyrics,
            };
            sc::apply(&d2, p, a, on)
                .map(from_status)
                .map_err(|e| format!("{e:?}"))
        }),
        ask: Rc::new(|title: &str, text: &str| crate::shell::confirm(title, text, &tl("修復(&R)"))),
        tell: Rc::new(crate::shell::info_box),
    }
}

/// 藍圖與測試共用的五列（路徑都是虛構的例子）：兩個現在有、一個指向舊的位置、一個沒有、一個別人的。
#[must_use]
pub fn sample_rows() -> Vec<Row> {
    vec![
        (Place::Menu, App::Studio, Status::Current),
        (Place::Menu, App::Lyrics, Status::Current),
        (
            Place::Desktop,
            App::Studio,
            Status::Stale(r"C:\Apps\Kotonoha\Kotonoha Studio.exe".into()),
        ),
        (Place::Desktop, App::Lyrics, Status::Missing),
        (
            Place::Startup,
            App::Lyrics,
            Status::Other(r"C:\Tools\LyricsHelper\helper.exe".into()),
        ),
    ]
}

/// 測試指令 `links.fake`：假的狀態與套用（不讀、不寫真的開始功能表與桌面），問一律「是」、告知印出來。
#[must_use]
pub fn fake_host() -> Host {
    let rows = Rc::new(RefCell::new(sample_rows()));
    let r2 = rows.clone();
    Host {
        state: Rc::new(move || Ok(rows.borrow().clone())),
        apply: Rc::new(move |p, a, on| {
            let mut v = r2.borrow_mut();
            let Some(row) = v.iter_mut().find(|(pp, aa, _)| *pp == p && *aa == a) else {
                return Err("沒有這一列".into());
            };
            if matches!(row.2, Status::Other(_)) {
                return Ok(row.2.clone());
            }
            row.2 = if on { Status::Current } else { Status::Missing };
            println!("測試：修復捷徑 假套用 {p:?} {a:?} {on}");
            Ok(row.2.clone())
        }),
        ask: Rc::new(|_, text| {
            println!("測試：修復捷徑 問：{}", text.replace('\n', "／"));
            true
        }),
        tell: Rc::new(|_, text| println!("測試：修復捷徑 告知：{}", text.replace('\n', "／"))),
    }
}

/// ui-shots 用（和藍圖 `bp-repair-shortcuts` 並排）：同一組五列。
pub fn shot_dialog() -> Result<crate::StudioLinksDialog, slint::PlatformError> {
    let l = Links::new(fake_host())?;
    l.fill(sample_rows());
    Ok(l.win.clone_strong())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_follows_state_and_only_stale_needs_fixing() {
        let rows = sample_rows();
        let checked: Vec<bool> = rows.iter().map(|r| initially_checked(&r.2)).collect();
        assert_eq!(checked, [true, true, true, false, false]);
        assert_eq!(
            changes(&rows, &checked),
            [(Place::Desktop, App::Studio, true)]
        );
    }

    #[test]
    fn create_remove_and_never_touch_others() {
        let rows = sample_rows();
        // 別人的那一列勾了也不算；拿掉第一個、加上桌面的 Lyrics
        let checked = [false, true, true, true, true];
        let ch = changes(&rows, &checked);
        assert!(ch.contains(&(Place::Menu, App::Studio, false)));
        assert!(ch.contains(&(Place::Desktop, App::Lyrics, true)));
        assert!(ch.iter().all(|c| c.0 != Place::Startup));
        assert_eq!(confirm_text(&ch).matches('・').count(), ch.len());
        let host = fake_host();
        assert!(run_changes(&host, &ch).is_empty());
        let after = (host.state)().unwrap_or_default();
        assert_eq!(after[0].2, Status::Missing);
        assert_eq!(after[3].2, Status::Current);
        assert!(matches!(after[4].2, Status::Other(_)));
    }

    #[test]
    fn status_line_drops_the_brackets() {
        for s in sample_rows().iter().map(|r| &r.2) {
            let line = status_line(s);
            assert!(!line.is_empty());
            assert!(!line.starts_with('（') && !line.ends_with('）'), "{line}");
            assert_eq!(status_text(s).trim_matches(['（', '）']), line);
        }
        assert_eq!(tone(&Status::Other(String::new())), 2);
        assert_eq!(tone(&Status::Stale(String::new())), 1);
    }

    #[test]
    fn availability_needs_the_released_launcher() {
        assert!(!available(None));
        assert!(!available(Some(Path::new("no-such-folder"))));
    }
}
