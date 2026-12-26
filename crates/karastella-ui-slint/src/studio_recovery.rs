//! Studio Rust 版的崩潰後復原清單（design/dialogs §3.2、§11 D13；
//! Qt 版 `apps/karastella_studio/autosave.py` 的 `collect`／`RecoveryDialog`／`discard`／`offer`）。
//!
//! - 列出工作目錄 `autosave/` 裡的自動存檔，加上之前選了「稍後再決定」的（待決清單；可能在舊的工作目錄）。
//!   不見了、看不懂的從待決清單拿掉。檔案格式和 Qt 版同一份：兩版寫的互相列得出來。
//! - 復原：開成未儲存的文件（主視窗做，[`Offer::on_recover`]）；剩下的進待決清單。
//! - 捨棄…：先在對話框裡問（PV-430；預設是取消）；工作目錄裡的刪檔，舊位置的只從待決清單拿掉。清單空了就關。
//! - 稍後再決定（Esc、關閉鈕同）：整份進待決清單，下次啟動再問。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::project::Limits;
use karastella_core::project::autosave::{self, Origin};
use karastella_core::sandbox::{ConfigDir, read_any};
use karastella_core::settings::Settings;
use karastella_core::settings::files::{add_pending, load_pending, may_look, remove_pending};
use slint::{ModelRc, VecModel};

/// 復原清單的一項（Qt 版 `Entry`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub session_id: String,
    pub origin: Origin,
    /// 寫的時間（RFC 3339 的 UTC 寫法，核心寫的）
    pub saved_at: String,
    /// 在目前的工作目錄裡（刪得掉）；否則是舊位置的（待決清單裡的）
    pub in_workdir: bool,
    /// 在待決清單裡
    pub pending: bool,
}

fn a(s: &str) -> String {
    crate::studio_transform::plain(crate::tc("Autosave", "", s))
}

impl Entry {
    /// 原來的檔（從沒存過的是 None）。
    #[must_use]
    pub fn origin_path(&self) -> Option<&Path> {
        match &self.origin {
            Origin::None => None,
            Origin::Project(p) | Origin::Lyrics(p) => Some(p),
        }
    }

    /// 清單上的名稱：原來的檔名；從沒存過的是「未命名」。
    #[must_use]
    pub fn name(&self) -> String {
        self.origin_path()
            .and_then(Path::file_name)
            .map_or_else(|| a("未命名"), |n| n.to_string_lossy().into_owned())
    }
}

/// 看一份檔是不是自動存檔；是的話回（工作階段 id, 原來的檔, 寫的時間）。
fn peek(path: &Path) -> Option<(String, Origin, String)> {
    let bytes = read_any(path, Settings::default().limits.file_bytes).ok()?;
    let info = autosave::peek(&bytes, &Limits::default()).ok()??;
    Some((info.session_id, info.origin, info.saved_at))
}

/// 工作目錄 `autosave/` 裡的，加上待決清單裡（可能在舊的工作目錄）還在的；不見了、看不懂的從待決清單拿掉
/// （Qt 版 `collect`）。
pub fn collect(config: Option<&ConfigDir>, workdir: Option<&Path>) -> Vec<Entry> {
    // 原來的檔記在使用者沒有用過的主機上（別人給的自動存檔）：當作沒有存過，不去看它在不在
    let known = |origin: Origin, f: &Path| {
        let far = match &origin {
            Origin::None => false,
            Origin::Project(p) | Origin::Lyrics(p) => {
                !may_look(config, &p.to_string_lossy(), Some(f))
            }
        };
        if far { Origin::None } else { origin }
    };
    let pending = config.map(|d| load_pending(d).0).unwrap_or_default();
    let pending_paths: Vec<PathBuf> = pending.iter().map(|p| PathBuf::from(&p.path)).collect();
    let mut out: Vec<Entry> = Vec::new();
    if let Some(wd) = workdir {
        let folder = wd.join(autosave::DIR);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && karastella_core::project::is_project_path(p))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        for f in files {
            let Some((session_id, origin, saved_at)) = peek(&f) else {
                continue;
            };
            let pending = pending_paths.contains(&f);
            out.push(Entry {
                origin: known(origin, &f),
                path: f,
                session_id,
                saved_at,
                in_workdir: true,
                pending,
            });
        }
    }
    for p in pending_paths {
        if out.iter().any(|e| e.path == p) {
            continue;
        }
        match p.is_file().then(|| peek(&p)).flatten() {
            Some((session_id, origin, saved_at)) => out.push(Entry {
                origin: known(origin, &p),
                path: p,
                session_id,
                saved_at,
                in_workdir: false,
                pending: true,
            }),
            None => {
                if let Some(d) = config {
                    let _ = remove_pending(d, &p.to_string_lossy());
                }
            }
        }
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SSZ` → 1970 起的秒數（核心寫的寫法；別的寫法 None）。
#[must_use]
pub fn unix_of_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // 公曆日期 → 1970-01-01 起的天數（Howard Hinnant 的 days_from_civil）
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

pub use crate::codes::local_text;

/// 自動存檔時間（Qt 版 `saved_at_text`；看不懂時照原字）。
#[must_use]
pub fn saved_at_text(e: &Entry) -> String {
    unix_of_rfc3339(&e.saved_at).map_or_else(|| e.saved_at.clone(), local_text)
}

/// 專案檔最後儲存（Qt 版 `project_saved_text`）：從沒存成專案（新的、歌詞檔）寫「從沒存過」，專案檔不見了寫「找不到專案檔」。
#[must_use]
pub fn project_saved_text(e: &Entry) -> String {
    let Origin::Project(p) = &e.origin else {
        return a("從未儲存");
    };
    let Ok(t) = std::fs::metadata(p).and_then(|m| m.modified()) else {
        return a("找不到專案檔");
    };
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    local_text(secs)
}

/// 第一句（Qt 版二選一）。
#[must_use]
pub fn head_text(crashed: bool) -> String {
    if crashed {
        a("上次未正常結束。以下是當時自動儲存的文件，要復原嗎？")
    } else {
        a("以下是先前選擇「稍後再決定」的自動存檔。")
    }
}

/// 清單下面那一行：在之前的工作目錄／原來是歌詞檔／原來是專案檔（Qt 版的工具提示，PV-430）；其他空的。
#[must_use]
pub fn where_text(e: Option<&Entry>) -> String {
    let Some(e) = e else {
        return String::new();
    };
    let shown = |p: &Path| p.display().to_string();
    if !e.in_workdir {
        return crate::tf(
            "Autosave",
            "此份位於先前的工作目錄：可以復原，但 {app} 無法將其刪除（{0}）。",
            &[&shown(&e.path)],
        );
    }
    match &e.origin {
        Origin::Lyrics(p) => crate::tf(
            "Autosave",
            "原始歌詞檔：{0}（復原後將以未儲存的專案開啟）",
            &[&shown(p)],
        ),
        Origin::Project(p) => crate::tf("Autosave", "原始專案檔：{0}", &[&shown(p)]),
        Origin::None => String::new(),
    }
}

/// 捨棄前的確認：（說明, 「是」的字）。
#[must_use]
pub fn ask_texts(e: &Entry) -> (String, String) {
    if e.in_workdir {
        (
            crate::tf(
                "Autosave",
                "要刪除「{0}」的自動存檔嗎？刪除後將無法復原。",
                &[&e.name()],
            ),
            a("捨棄(&D)"),
        )
    } else {
        (
            crate::tf(
                "Autosave",
                "此自動存檔位於先前的工作目錄，{app} 無法將其刪除（只會寫入目前的工作目錄）。要從清單中移除嗎？如不再需要，請自行刪除：\n{0}",
                &[&e.path.display().to_string()],
            ),
            a("從清單移除(&R)"),
        )
    }
}

/// 捨棄一項（已確認過）：工作目錄裡的刪檔，舊位置的只從待決清單拿掉（Qt 版 `discard`）。失敗回（代碼, 說明）。
pub fn discard(
    e: &Entry,
    workdir: Option<&Path>,
    config: Option<&ConfigDir>,
    config_path: Option<&Path>,
) -> Result<(), (String, String)> {
    if e.in_workdir
        && let Some(wd) = workdir
    {
        crate::studio_autosave::remove(&e.path, wd, Some(wd), config_path)?;
    }
    if e.pending
        && let Some(d) = config
    {
        let _ = remove_pending(d, &e.path.to_string_lossy());
    }
    Ok(())
}

/// 清單沒處理的（稍後再決定、或復原了別的）放進待決清單（已在的不重複）。
pub fn leave_pending(config: Option<&ConfigDir>, rest: &[Entry]) {
    let Some(d) = config else { return };
    for e in rest.iter().filter(|e| !e.pending) {
        let _ = add_pending(
            d,
            &e.path.to_string_lossy(),
            &e.session_id,
            std::time::SystemTime::now(),
        );
    }
}

/// 復原清單要的東西（主視窗給）。
pub struct Offer {
    pub crashed: bool,
    pub workdir: Option<PathBuf>,
    pub config: Option<Rc<ConfigDir>>,
    pub config_path: Option<PathBuf>,
    /// 帶著哪個檔打開的（[`concerns`]）
    pub opened: Option<PathBuf>,
    /// 選了「復原」：主視窗把它開成未儲存的文件
    pub on_recover: Box<dyn Fn(Entry)>,
}

/// 開著的復原清單。
pub struct Dialog {
    pub dlg: crate::StudioRecoveryDialog,
    entries: RefCell<Vec<Entry>>,
    offer: Offer,
    done: std::cell::Cell<bool>,
}

impl Dialog {
    /// 清單上還有幾份（測試、記錄用）。
    #[must_use]
    pub fn count(&self) -> usize {
        self.entries.borrow().len()
    }

    fn current(&self) -> Option<Entry> {
        let i = usize::try_from(self.dlg.get_current()).ok()?;
        self.entries.borrow().get(i).cloned()
    }

    fn fill(&self) {
        let rows: Vec<crate::RecoveryRow> = self
            .entries
            .borrow()
            .iter()
            .map(|e| crate::RecoveryRow {
                name: e.name().into(),
                saved: saved_at_text(e).into(),
                project: project_saved_text(e).into(),
            })
            .collect();
        let n = rows.len();
        self.dlg.set_rows(ModelRc::new(VecModel::from(rows)));
        self.pick(if n > 0 { 0 } else { -1 });
    }

    fn pick(&self, i: i32) {
        self.dlg.set_current(i);
        self.dlg
            .set_where(where_text(self.current().as_ref()).into());
    }

    fn recover(&self) {
        let Some(e) = self.current() else { return };
        if self.done.replace(true) {
            return;
        }
        let rest: Vec<Entry> = self
            .entries
            .borrow()
            .iter()
            .filter(|x| **x != e)
            .cloned()
            .collect();
        leave_pending(self.offer.config.as_deref(), &rest);
        if e.pending
            && let Some(d) = self.offer.config.as_deref()
        {
            let _ = remove_pending(d, &e.path.to_string_lossy());
        }
        let _ = crate::window_stack::hide(&self.dlg);
        (self.offer.on_recover)(e);
    }

    fn later(&self) {
        if self.done.replace(true) {
            return;
        }
        leave_pending(self.offer.config.as_deref(), &self.entries.borrow());
        let _ = crate::window_stack::hide(&self.dlg);
    }

    fn ask_discard(&self) {
        let Some(e) = self.current() else { return };
        let (text, yes) = ask_texts(&e);
        self.dlg.set_ask_text(text.into());
        self.dlg
            .set_ask_yes(crate::studio_transform::plain(yes).into());
        self.dlg.set_ask_no(a("取消").into());
        self.dlg.set_asking(true);
    }

    fn answer(&self, yes: bool) {
        self.dlg.set_asking(false);
        if !yes {
            return;
        }
        let Some(e) = self.current() else { return };
        if let Err((code, m)) = discard(
            &e,
            self.offer.workdir.as_deref(),
            self.offer.config.as_deref(),
            self.offer.config_path.as_deref(),
        ) {
            eprintln!("捨棄自動存檔失敗（{code}）：{m}");
            self.dlg.set_where(
                crate::tf(
                    "Autosave",
                    "無法捨棄：{0}",
                    &[&crate::codes::code_text(
                        &code,
                        &std::collections::BTreeMap::new(),
                    )],
                )
                .into(),
            );
            return;
        }
        self.entries.borrow_mut().retain(|x| *x != e);
        if self.entries.borrow().is_empty() {
            self.done.set(true);
            let _ = crate::window_stack::hide(&self.dlg);
            return;
        }
        self.fill();
    }

    fn open_folder(&self) {
        let Some(e) = self.current() else { return };
        if let Some(dir) = e.path.parent() {
            let _ = crate::shell::open_folder(dir);
        }
    }
}

/// 帶著檔打開時要不要列：Android 的編輯器都是從播放器帶著那一首打開，照桌面「帶檔就不列」的話永遠看不到復原清單。
/// 所以上次沒有正常結束、或清單裡有這一首的，就列；別首的「稍後再決定」不每次打擾。沒帶檔時有就列。
fn concerns(entries: &[Entry], crashed: bool, opened: Option<&Path>) -> bool {
    let Some(p) = opened else { return true };
    crashed
        || entries
            .iter()
            .any(|e| matches!(&e.origin, Origin::Project(o) | Origin::Lyrics(o) if o == p))
}

/// 啟動時：有自動存檔就列出來（Qt 版 `offer`）。沒有可列的回 None。
pub fn offer(offer: Offer) -> Option<Rc<Dialog>> {
    let entries = collect(offer.config.as_deref(), offer.workdir.as_deref());
    if entries.is_empty() || !concerns(&entries, offer.crashed, offer.opened.as_deref()) {
        return None;
    }
    open(offer, entries)
}

/// ui-shots 用（做完的畫面和藍圖並排）：實際的清單，樣本和藍圖同一份——專案檔「樣本曲 A」、歌詞檔「樣本曲 B」、
/// 從沒存過的一份，選第二列。`dir` 當工作目錄、專案檔經沙箱寫在裡面（「專案檔最後儲存」＝出圖當下）；自動存檔的時間照這台電腦的時區寫。
/// `asking`＝按了捨棄之後。
pub fn shot_dialog(dir: &Path, asking: bool) -> Option<Rc<Dialog>> {
    let sb = karastella_core::sandbox::Sandbox::open(
        dir,
        &karastella_core::sandbox::Policy {
            broad_confirmed: true,
            ..karastella_core::sandbox::Policy::default()
        },
    )
    .ok()?;
    let project = dir.join("樣本曲 A.ktnproj");
    sb.write_atomic(&project, b"").ok()?;
    let entry = |n: u8, origin: Origin, saved_at: &str| Entry {
        path: dir.join(format!("{}.ktnproj", n.to_string().repeat(32))),
        session_id: n.to_string().repeat(32),
        origin,
        saved_at: saved_at.into(),
        in_workdir: true,
        pending: false,
    };
    let entries = vec![
        entry(1, Origin::Project(project), "2000-01-03T00:00:00Z"),
        entry(
            2,
            Origin::Lyrics(PathBuf::from(r"D:\Karastella\歌詞\樣本曲 B.lrc")),
            "2000-01-02T00:00:00Z",
        ),
        entry(3, Origin::None, "2000-01-01T00:00:00Z"),
    ];
    let d = open(
        Offer {
            crashed: true,
            workdir: None,
            config: None,
            config_path: None,
            opened: None,
            on_recover: Box::new(|_| {}),
        },
        entries,
    )?;
    d.pick(1);
    if asking {
        d.ask_discard();
    }
    Some(d)
}

fn open(offer: Offer, entries: Vec<Entry>) -> Option<Rc<Dialog>> {
    let dlg = crate::StudioRecoveryDialog::new().ok()?;
    dlg.set_text(crate::RecoveryText {
        title: a("崩潰後復原").into(),
        h_name: a("專案").into(),
        h_saved: a("自動存檔時間").into(),
        h_project: a("專案檔最後儲存").into(),
        // 按鈕的字留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）；右鍵選單共用同一個字，選單項目用 Mn.shown 拿掉
        recover: crate::tc("Autosave", "", "復原(&R)").into(),
        discard: crate::tc("Autosave", "", "捨棄…(&D)").into(),
        later: crate::tc("Autosave", "", "稍後再決定(&L)").into(),
        open: crate::tc("Autosave", "", "開啟所在資料夾(&O)").into(),
    });
    dlg.set_head(head_text(offer.crashed).into());
    let d = Rc::new(Dialog {
        dlg,
        entries: RefCell::new(entries),
        offer,
        done: std::cell::Cell::new(false),
    });
    d.fill();
    let w = Rc::downgrade(&d);
    let on = Rc::new(move |f: &dyn Fn(&Dialog)| {
        if let Some(d) = w.upgrade() {
            f(&d);
        }
    });
    {
        let on = on.clone();
        d.dlg.on_pick(move |i| on(&|d| d.pick(i)));
    }
    {
        let on = on.clone();
        d.dlg.on_recover(move || on(&|d| d.recover()));
    }
    {
        let on = on.clone();
        d.dlg.on_discard(move || on(&|d| d.ask_discard()));
    }
    {
        let on = on.clone();
        d.dlg.on_ask_answer(move |yes| on(&|d| d.answer(yes)));
    }
    {
        let on = on.clone();
        d.dlg.on_later(move || on(&|d| d.later()));
    }
    {
        let on = on.clone();
        d.dlg.on_open_folder(move || on(&|d| d.open_folder()));
    }
    {
        // 關閉鈕＝稍後再決定
        let on = on.clone();
        crate::window_stack::on_close(&d.dlg, move || {
            on(&|d| d.later());
            slint::CloseRequestResponse::HideWindow
        });
    }
    crate::window_stack::show(&d.dlg).ok()?;
    Some(d)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn entry(origin: Origin, in_workdir: bool) -> Entry {
        Entry {
            path: PathBuf::from("wd/autosave/0123456789abcdef0123456789abcdef.ktnproj"),
            session_id: "0123456789abcdef0123456789abcdef".into(),
            origin,
            saved_at: "2000-01-01T00:00:00Z".into(),
            in_workdir,
            pending: false,
        }
    }

    #[test]
    fn rfc3339_round_trips_through_the_core_writer() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(951_868_799);
        let s = karastella_core::settings::files::rfc3339(t);
        assert_eq!(unix_of_rfc3339(&s), Some(951_868_799));
        assert_eq!(unix_of_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_of_rfc3339("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(unix_of_rfc3339("2000-01-01 00:00:00"), None);
        assert_eq!(unix_of_rfc3339("2000-13-01T00:00:00Z"), None);
    }

    #[test]
    fn opening_with_a_file_lists_after_a_crash_or_for_that_song() {
        let song = PathBuf::from("songs/b.lrc");
        let list = [
            entry(Origin::None, true),
            entry(Origin::Lyrics(song.clone()), true),
        ];
        let other = Path::new("songs/c.lrc");
        assert!(concerns(&list, false, None));
        assert!(concerns(&list, false, Some(&song)));
        assert!(concerns(&list, true, Some(other)));
        assert!(!concerns(&list, false, Some(other)));
    }

    #[test]
    fn names_and_texts_follow_the_origin() {
        let none = entry(Origin::None, true);
        assert_eq!(none.name(), a("未命名"));
        assert_eq!(project_saved_text(&none), a("從未儲存"));
        assert_eq!(where_text(Some(&none)), "");
        let lyr = entry(Origin::Lyrics(PathBuf::from("songs/b.lrc")), true);
        assert_eq!(lyr.name(), "b.lrc");
        assert_eq!(project_saved_text(&lyr), a("從未儲存"));
        assert!(where_text(Some(&lyr)).contains("b.lrc"));
        let gone = entry(
            Origin::Project(PathBuf::from("target/no-such-dir/a.ktnproj")),
            true,
        );
        assert_eq!(project_saved_text(&gone), a("找不到專案檔"));
        assert!(where_text(Some(&gone)).contains("a.ktnproj"));
        let old = entry(Origin::None, false);
        assert!(where_text(Some(&old)).contains("autosave"));
        assert_eq!(where_text(None), "");
        assert_ne!(head_text(true), head_text(false));
        // 在目前的工作目錄：問刪除；舊位置：問從清單拿掉
        assert_ne!(ask_texts(&none).1, ask_texts(&old).1);
        assert!(!saved_at_text(&none).is_empty());
    }

    #[test]
    fn collect_lists_workdir_files_and_live_pending_ones() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("studio-recovery")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let (wd, old, cfg) = (root.join("wd"), root.join("old"), root.join("cfg"));
        for d in [&wd, &old, &cfg] {
            std::fs::create_dir_all(d).unwrap();
        }
        let config = ConfigDir::open(&cfg, true).unwrap();
        // 一份在目前的工作目錄、一份在舊的工作目錄（待決清單裡）、一份待決但檔已經不見
        let mut s = karastella_core::edit::session::Session::new_empty();
        s.mark_recovered();
        let write = |w: &Path, id: &str| {
            let mut asv = crate::studio_autosave::Autosaver::new();
            asv.session_id = id.to_string();
            let crate::studio_autosave::Step::Write(job) = asv.plan(Some(&s), None, false, Some(w))
            else {
                panic!("該寫一份");
            };
            crate::studio_autosave::write_snapshot(&job, Some(&cfg)).unwrap()
        };
        let here = write(&wd, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let there = write(&old, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        let now = std::time::SystemTime::now();
        add_pending(
            &config,
            &there.to_string_lossy(),
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            now,
        )
        .unwrap();
        let ghost = old
            .join("autosave")
            .join("cccccccccccccccccccccccccccccccc.ktnproj");
        add_pending(
            &config,
            &ghost.to_string_lossy(),
            "cccccccccccccccccccccccccccccccc",
            now,
        )
        .unwrap();
        let got = collect(Some(&config), Some(&wd));
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].path, here);
        assert!(got[0].in_workdir && !got[0].pending);
        assert_eq!(got[1].path, there);
        assert!(!got[1].in_workdir && got[1].pending);
        // 不見的那一筆從待決清單拿掉了
        let left: Vec<String> = load_pending(&config)
            .0
            .into_iter()
            .map(|p| p.path)
            .collect();
        assert_eq!(left, vec![there.to_string_lossy().into_owned()]);
        // 別人給的自動存檔：原來的檔記在沒有用過的主機上時當作沒有存過（不去看它在不在）；用過的照實列
        let far = Path::new(r"\\kt-no-such-host\work\p.kstproj");
        let mut asv = crate::studio_autosave::Autosaver::new();
        asv.session_id = "dddddddddddddddddddddddddddddddd".into();
        let crate::studio_autosave::Step::Write(job) =
            asv.plan(Some(&s), Some(far), false, Some(&wd))
        else {
            panic!("該寫一份");
        };
        let given = crate::studio_autosave::write_snapshot(&job, Some(&cfg)).unwrap();
        let origin = || {
            let all = collect(Some(&config), Some(&wd));
            all.into_iter().find(|e| e.path == given).unwrap().origin
        };
        assert_eq!(origin(), Origin::None);
        karastella_core::settings::files::remember_host(&config, &far.to_string_lossy()).unwrap();
        assert_eq!(origin(), Origin::Project(far.into()));
        std::fs::remove_file(&given).unwrap();
        // 稍後再決定：目前工作目錄的那一份也進待決清單；捨棄：刪檔並拿掉
        leave_pending(Some(&config), &got);
        assert_eq!(load_pending(&config).0.len(), 2);
        let again = collect(Some(&config), Some(&wd));
        assert!(again[0].pending);
        discard(&again[0], Some(&wd), Some(&config), Some(&cfg)).unwrap();
        assert!(!here.exists());
        discard(&again[1], Some(&wd), Some(&config), Some(&cfg)).unwrap();
        assert!(there.exists(), "舊位置的不刪");
        assert!(load_pending(&config).0.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
