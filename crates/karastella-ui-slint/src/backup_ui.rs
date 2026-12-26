//! 備份與還原的畫面（docs/design/backup-restore.md；檔案格式與規則在核心的 `backup`）。
//!
//! - 設定 ▸ 備份與還原：[`open_create`]、[`open_restore`]、[`undo`]。讀檔、寫檔、核對都在背景做。
//! - 手機、平板用系統的「儲存到…」與選檔畫面；電視沒有那些畫面：存到「下載」的 `Karastella` 資料夾，還原時從那裡列出來選
//!   （要「所有檔案」的權限）。
//! - App 啟動時 [`recover`]：上次還原做到一半就退回。

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use karastella_core::backup::{self, Item, Place, Places};
use karastella_core::sandbox::{self, APP_SAVED, ConfigDir, IoError, Policy, RemoveOp, Sandbox};
use karastella_core::settings::files;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::intent::{CopyError, Picked};
use crate::restoring::last_place;
use crate::{BackupRow, StudioBackupDialog, StudioStartCard, tc, tf};

const CTX: &str = "Backup";
/// 自動存檔、樣式包在工作資料夾裡的名稱。
const AUTOSAVE: &str = "autosave";
const SKINS: &str = "skins";
/// 做好、還沒交給系統存出去的備份檔（App 資料夾裡；存完就刪）。
const OUT: &str = "cache/backup-out.ksbackup";
/// 選好的備份檔先複製到這裡再讀（App 資料夾裡；用完就刪）。
const IN: &str = "cache/backup-in.ksbackup";
/// 電視存在「下載」的哪個資料夾。
const TV_DIR: &str = "/storage/emulated/0/Download/Karastella";

fn t(s: &str) -> String {
    karastella_core::brand::substitute(&tc(CTX, "", s)).into_owned()
}

/// 畫面上的一列放哪幾項（播放清單與讀音表併成一列）。
const ROWS: [&[Item]; 7] = [
    &[Item::Settings],
    &[Item::Lyrics],
    &[Item::Unsaved],
    &[Item::Records],
    &[Item::Playlists, Item::Readings],
    &[Item::Skins],
    &[Item::Fonts],
];

/// 一種東西放在哪裡：沙箱與裡面的資料夾。
struct Spot {
    sandbox: Sandbox,
    dir: &'static str,
}

impl Spot {
    fn open(at: &Path, dir: &'static str) -> Result<Spot, IoError> {
        // 範圍很大的工作資料夾，選它的時候程式已經再問過一次，這裡照收
        let policy = Policy {
            broad_confirmed: true,
            ..Policy::default()
        };
        Sandbox::open(at, &policy).map(|sandbox| Spot { sandbox, dir })
    }

    fn place(&self) -> Place<'_> {
        Place {
            sandbox: &self.sandbox,
            dir: self.dir,
        }
    }
}

/// 打開的資料夾；[`Places`] 借用它。退回上次的還原時可能有開不了的（在拔掉的記憶卡上）。
struct Folders {
    config: ConfigDir,
    lyrics: Option<Spot>,
    /// 編輯器的自動存檔
    studio: Option<Spot>,
    /// 快速打點的自動存檔
    tap: Option<Spot>,
    playlists: Option<Spot>,
    skins: Option<Spot>,
}

impl Folders {
    /// 退回、復原用：照上次還原當時的位置開（還原之後可能換過工作資料夾，較舊的版本放的位置也不同）。
    fn of_last(dir: &Path) -> Result<Folders, backup::Error> {
        let config = ConfigDir::open(dir, false)?;
        let j = backup::journal(&config).ok_or(backup::Error::Nothing)?;
        let spot = |id: &str, dir: &'static str| {
            let (at, whole) = last_place(&j.roots, id)?;
            Spot::open(at, if whole { "" } else { dir }).ok()
        };
        Ok(Folders {
            lyrics: spot("lyrics", APP_SAVED),
            studio: spot("studio", AUTOSAVE),
            tap: spot("tap", AUTOSAVE),
            playlists: spot("playlists", crate::player::PLAYLIST_DIR),
            skins: spot("skins", SKINS),
            config,
        })
    }

    fn open(dir: &Path) -> Result<Folders, backup::Error> {
        let base = crate::tablet_settings::work_dir_of(dir);
        // 沒有另外設定工作資料夾時，編輯器用 App 資料夾的 `saved/`
        let own = base == dir;
        let work = if own {
            Sandbox::open(dir, &Policy::default())?.create_dir_all(Path::new(APP_SAVED))?;
            dir.join(APP_SAVED)
        } else {
            base.clone()
        };
        Ok(Folders {
            config: ConfigDir::open(dir, false)?,
            // 編輯器直接存在工作資料夾裡，快速打點存在它的 `saved/`：整個都收
            lyrics: Some(if own {
                Spot::open(dir, APP_SAVED)?
            } else {
                Spot::open(&base, "")?
            }),
            studio: Some(Spot::open(&work, AUTOSAVE)?),
            tap: Some(Spot::open(&base, AUTOSAVE)?),
            // 播放清單一律在 App 資料夾，不跟著工作資料夾走
            playlists: Some(Spot::open(dir, crate::player::PLAYLIST_DIR)?),
            skins: Some(Spot::open(&base, SKINS)?),
        })
    }

    fn places(&self) -> Places<'_> {
        Places {
            config: &self.config,
            lyrics: self.lyrics.as_ref().map(Spot::place),
            studio: self.studio.as_ref().map(Spot::place),
            tap: self.tap.as_ref().map(Spot::place),
            playlists: self.playlists.as_ref().map(Spot::place),
            skins: self.skins.as_ref().map(|s| &s.sandbox),
        }
    }

    /// 每一種都開得了。
    fn all_open(&self) -> bool {
        self.lyrics.is_some()
            && self.studio.is_some()
            && self.tap.is_some()
            && self.playlists.is_some()
            && self.skins.is_some()
    }
}

fn this_app() -> backup::AppInfo {
    backup::AppInfo {
        version: karastella_core::brand::version_label().0,
        platform: "android".into(),
        device: crate::intent::device_model().unwrap_or_default(),
    }
}

/// 啟動時叫：上次還原做到一半（App 被關掉）就退回原來的樣子。這時還沒有畫面，查不到介面語言的字：等畫面好了再說。
pub(crate) fn recover(dir: &Path) {
    // 上次的還原還在背景做（關掉 App 又打開、行程沒有結束）：等它
    let _alone = crate::restoring::alone();
    // 上次在備份或還原的途中被關掉：暫存的備份檔（可能很大）留在那裡
    drop_temp(dir);
    let r = put_back_unfinished(dir);
    match &r {
        Ok(None) => return,
        Ok(Some(left)) => crate::say!("備份：上次還原沒有做完，已退回；留著 {left} 個檔"),
        Err(e) => crate::say!("備份：上次還原退不回去（{e}）"),
    }
    RECOVERED.with(|c| *c.borrow_mut() = Some(r));
}

/// 上次的還原（或復原）沒有做完就退回；照當時的位置開。
fn put_back_unfinished(dir: &Path) -> Result<Option<usize>, backup::Error> {
    if last_restore(dir).is_none_or(|j| j.done) {
        return Ok(None);
    }
    Folders::of_last(dir).and_then(|f| backup::recover(&f.places()))
}

fn last_restore(dir: &Path) -> Option<backup::Journal> {
    ConfigDir::open(dir, false)
        .ok()
        .and_then(|c| backup::journal(&c))
}

/// 有可以復原的還原嗎。
pub(crate) fn can_undo(dir: &Path) -> bool {
    last_restore(dir).is_some_and(|j| j.done)
}

/// 上次備份的時間與大小（設定頁顯示的字）。
pub(crate) fn last(dir: &Path) -> String {
    last_of(dir).unwrap_or_else(|| t("尚未建立"))
}

fn last_of(dir: &Path) -> Option<String> {
    let cd = ConfigDir::open(dir, false).ok()?;
    let ui = files::load_ui_state(&cd, SystemTime::now()).state;
    let b = ui.get("backup")?;
    let when = crate::codes::local_text(b.get("at")?.as_i64()?);
    Some(tf(
        CTX,
        "{0}（{1}）",
        &[&when, &size_text(b.get("bytes")?.as_u64()?)],
    ))
}

fn note_backup(dir: &Path, bytes: u64) {
    let at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    remember(
        dir,
        "backup",
        serde_json::json!({ "at": at, "bytes": bytes }),
    );
}

/// 記在介面狀態裡。
fn remember(dir: &Path, key: &str, v: serde_json::Value) {
    if let Ok(cd) = ConfigDir::open(dir, false) {
        let mut ui = files::load_ui_state(&cd, SystemTime::now()).state;
        ui.insert(key.into(), v);
        if let Err(e) = files::save_ui_state(&cd, &ui) {
            crate::say!("備份：{key} 記不了（{}）", e.diagnostic().code);
        }
    }
}

/// 大小（1 KB＝1,024）；沒有內容時是空的。
fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    let (kb, mb, gb) = (1024.0, 1024.0 * 1024.0, 1024.0 * 1024.0 * 1024.0);
    if bytes == 0 {
        String::new()
    } else if b < mb {
        format!("{} KB", (b / kb).ceil())
    } else if b < gb {
        format!("{:.1} MB", b / mb)
    } else {
        format!("{:.1} GB", b / gb)
    }
}

/// 一列的名稱，附上數量。
fn row_name(items: &[Item], count: impl Fn(Item) -> usize) -> String {
    let n = |i: Item| count(i).to_string();
    match items[0] {
        Item::Settings => t("設定"),
        Item::Lyrics => tf(CTX, "儲存的歌詞（{0} 首）", &[&n(Item::Lyrics)]),
        Item::Unsaved => tf(CTX, "尚未儲存的進度（{0} 首）", &[&n(Item::Unsaved)]),
        Item::Records => tf(CTX, "每首歌記住的設定（{0} 筆）", &[&n(Item::Records)]),
        Item::Playlists | Item::Readings => tf(
            CTX,
            "播放清單（{0} 份）與讀音表（{1} 個）",
            &[&n(Item::Playlists), &n(Item::Readings)],
        ),
        Item::Skins => tf(CTX, "樣式包（{0} 份）", &[&n(Item::Skins)]),
        Item::Fonts => tf(CTX, "加入的字型（{0} 個）", &[&n(Item::Fonts)]),
    }
}

/// 做不下去的原因，給人看的一句。
fn why(e: &backup::Error) -> String {
    use backup::Error as E;
    match e {
        E::NotBackup(_) => t("此檔案不是 {app} 的備份，或檔案已毀損。"),
        E::Newer(_) => t("此備份由較新的版本建立，請先更新 {app}。"),
        E::TooLarge(_) => t("備份的內容超過大小上限。"),
        E::Changed(_) => t("備份檔在讀取期間已變更或毀損，請重新選擇。"),
        E::Appeared(name) => tf(
            CTX,
            "還原期間出現同名的檔案（{0}），已回復為還原之前的狀態。請再試一次。",
            &[name],
        ),
        E::Nothing => t("沒有需要還原的內容。"),
        E::Canceled => t("已取消。"),
        E::Stuck(_) => t("還原失敗，且未能完全回復。請重新啟動 {app}，屆時將再次嘗試回復。"),
        E::Io(e) if e.code == "io.disk_full" => t("儲存空間不足。"),
        E::Io(_) | E::Save(_) => t("無法讀取或寫入檔案。"),
    }
}

fn message(title: &str, text: &str) {
    crate::shell::on_screen(
        crate::shell::Kind::Info,
        title,
        text,
        &[t("確定")],
        0,
        0,
        false,
        |_| {},
    );
}

/// 做到一半的進度：背景寫、畫面讀。
#[derive(Clone, Default)]
struct Work {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Work {
    fn step(&self) -> impl FnMut(u64, u64) -> bool + Send + 'static {
        let w = self.clone();
        move |done, total| {
            w.done.store(done, Ordering::Relaxed);
            w.total.store(total, Ordering::Relaxed);
            !w.stop.load(Ordering::Relaxed)
        }
    }

    fn ratio(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            0.0
        } else {
            (self.done.load(Ordering::Relaxed) as f64 / total as f64) as f32
        }
    }
}

thread_local! {
    /// 開著的對話框：留著它才活著；一次一個
    static DLG: RefCell<Option<StudioBackupDialog>> = const { RefCell::new(None) };
    /// 做到一半的工作（按取消、返回鍵時停下來）
    static WORK: RefCell<Option<Work>> = const { RefCell::new(None) };
    static TICK: slint::Timer = slint::Timer::default();
    /// 對話框關掉之後叫一次（設定頁換上「上次備份」）
    static CLOSED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    /// App 資料夾：關掉對話框時把暫存的備份檔刪掉
    static TEMP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// 從別的 App 送來、複製在 `opened/` 裡的那一份（相對路徑）：也是用完就刪
    static OPENED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// 還在備份、還原或復原（到放回來的都讀進去為止）：說一聲、回 true，不開新的。
/// 別的 App 可以隨時再送一份備份檔來；兩個還原同時做，會互相退回、改到同一份紀錄。
fn in_progress(title: &str) -> bool {
    let on = working();
    if on {
        message(title, &t("備份或還原仍在進行中。請於完成後再試一次。"));
    }
    on
}

/// 對話框開著，或還有工作在做：換歌要重建畫面，等這裡結束再換（不然對話框不見，還原之後的重新讀取也不會做）。
pub(crate) fn holds_screen() -> bool {
    working() || DLG.with(|d| d.borrow().is_some())
}

fn working() -> bool {
    crate::restoring::on() || WORK.with(|w| w.borrow().is_some())
}

/// 換一個新的對話框；取消、返回鍵、✕：做到一半時先停工作，否則關掉。還有工作在做時不換、回 None。
fn dialog(dir: &Path, heading: &str) -> Option<StudioBackupDialog> {
    if in_progress(heading) {
        return None;
    }
    close();
    TEMP.with(|t| *t.borrow_mut() = Some(dir.to_path_buf()));
    let d = StudioBackupDialog::new().ok()?;
    d.set_heading(heading.into());
    d.set_cancel_text(t("取消").into());
    d.on_cancel(|| {
        if !stop_work() {
            later_close();
        }
    });
    crate::window_stack::on_close(&d, || {
        if stop_work() {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        later_close();
        slint::CloseRequestResponse::HideWindow
    });
    DLG.with(|c| *c.borrow_mut() = Some(d.clone_strong()));
    Some(d)
}

fn show(d: &StudioBackupDialog) {
    if let Err(e) = crate::window_stack::show(d) {
        crate::say!("備份：對話框開不起來（{e}）");
    }
}

/// 有工作在做就叫它停、回 true。
fn stop_work() -> bool {
    WORK.with(|w| {
        w.borrow().as_ref().is_some_and(|w| {
            w.stop.store(true, Ordering::Relaxed);
            true
        })
    })
}

fn close() {
    if let Some(d) = DLG.with(|c| c.borrow_mut().take()) {
        let _ = crate::window_stack::hide(&d);
    }
    if let Some(dir) = TEMP.with(|t| t.borrow_mut().take()) {
        drop_temp(&dir);
    }
    if let Some(f) = CLOSED.with(|c| c.borrow_mut().take()) {
        f();
    }
}

/// 下一次對話框關掉之後要做的。
pub(crate) fn when_closed(f: impl Fn() + 'static) {
    CLOSED.with(|c| *c.borrow_mut() = Some(Box::new(f)));
}

/// 不在它自己的回呼裡放掉（下一輪才放）。
fn later_close() {
    let _ = slint::invoke_from_event_loop(close);
}

/// 開始一段工作：畫面換成進度。
fn begin(d: &StudioBackupDialog, text: &str) -> Work {
    let w = Work::default();
    d.set_busy(true);
    d.set_progress(0.0);
    d.set_busy_text(text.into());
    WORK.with(|c| *c.borrow_mut() = Some(w.clone()));
    let (weak, w2) = (d.as_weak(), w.clone());
    TICK.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                if let Some(d) = weak.upgrade() {
                    d.set_progress(w2.ratio());
                }
            },
        );
    });
    w
}

fn finish_work() {
    TICK.with(slint::Timer::stop);
    WORK.with(|c| *c.borrow_mut() = None);
}

/// 在背景做，做完在畫面這邊接著做。很快就做完的也等到下一輪：接著做的那一段會換掉按鈕的回呼，不能還在那個回呼裡。
fn run<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    crate::later::run_then(
        work,
        || {},
        |r| slint::Timer::single_shot(std::time::Duration::ZERO, move || then(r)),
    );
}

fn failed(title: &str, e: &backup::Error) {
    crate::say!("備份：{e}");
    close();
    if *e != backup::Error::Canceled {
        message(title, &why(e));
    }
}

/// 清單勾選之後：換那一列、重算（合計、能不能按）。
fn wire_rows(d: &StudioBackupDialog, rows: &Rc<VecModel<BackupRow>>, after: impl Fn() + 'static) {
    d.set_rows(ModelRc::from(rows.clone()));
    after();
    let rows = rows.clone();
    d.on_toggled(move |i| {
        let Ok(i) = usize::try_from(i) else { return };
        if let Some(mut r) = rows.row_data(i).filter(|r| r.enabled) {
            r.on = !r.on;
            rows.set_row_data(i, r);
            after();
        }
    });
}

fn chosen(rows: &VecModel<BackupRow>, shown: &[&[Item]]) -> BTreeSet<Item> {
    rows.iter()
        .zip(shown)
        .filter(|(r, _)| r.on)
        .flat_map(|(_, items)| items.iter().copied())
        .collect()
}

// ───────────────────────── 建立

/// 「建立備份…」。
pub(crate) fn open_create(dir: &Path) {
    let dir = dir.to_path_buf();
    let Some(d) = dialog(&dir, &t("建立備份")) else {
        return;
    };
    let w = begin(&d, &t("正在計算大小…"));
    show(&d);
    let d2 = dir.clone();
    run(
        move || {
            let plugins = plugins();
            Folders::open(&d2)
                .map(|f| backup::collect(&f.places(), plugins, &crate::ext::read_extensions()))
        },
        move |r| {
            finish_work();
            if w.stop.load(Ordering::Relaxed) {
                close();
                return;
            }
            match r {
                Ok(c) => choose_items(&d, &dir, c),
                Err(e) => failed(&t("建立備份"), &e),
            }
        },
    );
}

fn plugins() -> Vec<backup::PluginNote> {
    crate::ext::installed()
        .into_iter()
        .map(|(id, name, version)| backup::PluginNote { id, name, version })
        .collect()
}

fn choose_items(d: &StudioBackupDialog, dir: &Path, c: backup::Collected) {
    let tv = crate::intent::is_tv();
    d.set_busy(false);
    d.set_ask(t("請選擇要放入備份的項目：").into());
    d.set_ok_text(
        if tv {
            t("儲存")
        } else {
            t("選擇位置…")
        }
        .into(),
    );
    let mut hint = t(
        "備份包含歌曲的檔名與歌詞，不包含密碼。音樂檔不另外收錄；專案檔中嵌入的音訊會一併包含。系統授權的資料夾只記錄名稱，還原後需要重新選擇。",
    );
    if tv {
        hint = format!("{}\n{hint}", t("儲存位置：下載（Download）/Karastella"));
    }
    d.set_hint(hint.into());
    let bytes: Vec<u64> = ROWS
        .iter()
        .map(|r| r.iter().map(|i| c.counted(*i).bytes).sum())
        .collect();
    let rows = Rc::new(VecModel::from(
        ROWS.iter()
            .zip(&bytes)
            .map(|(r, &n)| BackupRow {
                name: row_name(r, |i| c.counted(i).count).into(),
                note: if n > 0 {
                    row_note(r[0])
                } else {
                    t("無資料")
                }
                .into(),
                size: size_text(n).into(),
                on: n > 0 && r.iter().all(|i| i.default_on()),
                enabled: n > 0,
            })
            .collect::<Vec<_>>(),
    ));
    let (r2, w) = (rows.clone(), d.as_weak());
    wire_rows(d, &rows, move || {
        let Some(d) = w.upgrade() else { return };
        let n: u64 = r2
            .iter()
            .zip(&bytes)
            .filter(|(r, _)| r.on)
            .map(|(_, b)| *b)
            .sum();
        let shown = if n > 0 { size_text(n) } else { "0 KB".into() };
        d.set_total(tf(CTX, "備份檔大小約 {0}", &[&shown]).into());
        d.set_can_ok(n > 0);
    });
    let c = Cell::new(Some(c));
    let (dir, w) = (dir.to_path_buf(), d.as_weak());
    d.on_ok(move || {
        if let (Some(d), Some(c)) = (w.upgrade(), c.take()) {
            write(&d, &dir, c, chosen(&rows, &ROWS), tv);
        }
    });
}

fn row_note(item: Item) -> String {
    match item {
        Item::Settings => t("外觀、操作與快捷鍵"),
        Item::Lyrics => t("在 App 內打點或編輯後儲存的檔案"),
        Item::Unsaved => t("自動存檔"),
        Item::Fonts => t("檔案較大。與他人分享備份前，請先確認字型的授權。"),
        _ => String::new(),
    }
}

/// 寫成檔、交給系統存出去。
fn write(
    d: &StudioBackupDialog,
    dir: &Path,
    c: backup::Collected,
    select: BTreeSet<Item>,
    tv: bool,
) {
    let mut step = begin(d, &t("正在建立備份…")).step();
    let (dir, dlg, d2) = (dir.to_path_buf(), d.clone_strong(), dir.to_path_buf());
    run(
        move || -> Result<(u64, Vec<backup::Skipped>), backup::Error> {
            // 暫存檔一律放 App 資料夾，不管工作資料夾設在哪裡
            let sb = Sandbox::open(&d2, &Policy::default())?;
            sb.create_dir_all(Path::new("cache"))?;
            let app = this_app();
            let mut skipped = Vec::new();
            sb.write_atomic_with(Path::new(OUT), |f| {
                let done = backup::write(f, &c, &select, &app, SystemTime::now(), &mut step)?;
                skipped = done.skipped;
                Ok::<(), backup::Error>(())
            })?;
            Ok((sandbox::file_size_any(&d2.join(OUT))?, skipped))
        },
        move |r| {
            finish_work();
            match r {
                Ok((bytes, skipped)) => hand_over(&dlg, &dir, bytes, skipped, tv),
                Err(e) => {
                    failed(&t("建立備份"), &e);
                }
            }
        },
    );
}

fn drop_temp(dir: &Path) {
    if let Ok(cd) = ConfigDir::open(dir, false) {
        let _ = cd.remove(OUT);
        let _ = cd.remove(IN);
    }
    if let Some(rel) = OPENED.with(|o| o.borrow_mut().take()) {
        drop_opened(dir, rel);
    }
}

/// 刪掉複製在 `opened/` 裡的那一份。
fn drop_opened(dir: &Path, rel: PathBuf) {
    if let Ok(sb) = Sandbox::open(dir, &Policy::default())
        && let Err(e) = sb.remove(&RemoveOp::OpenedFile(rel))
    {
        crate::say!("備份：送來的那一份刪不掉（{}）", e.code);
    }
}

/// 送來的檔複製在 `opened/` 裡的位置；「所有檔案」開著時是原本的檔，不能刪（None）。
fn in_opened(dir: &Path, p: &Path) -> Option<PathBuf> {
    p.strip_prefix(dir.join("opened"))
        .ok()
        .map(Path::to_path_buf)
}

fn hand_over(
    d: &StudioBackupDialog,
    dir: &Path,
    bytes: u64,
    skipped: Vec<backup::Skipped>,
    tv: bool,
) {
    let day = crate::intent::local_stamp()
        .and_then(|s| s.get(..10).map(str::to_owned))
        .unwrap_or_else(|| "backup".into());
    let name = format!("karastella-{day}.{}", backup::EXTENSION);
    d.set_busy_text(t("正在儲存…").into());
    d.set_progress(0.0);
    // 系統的畫面自己有「取消」；存完之前返回鍵不關對話框（關掉會刪掉還在複製的暫存檔）
    d.set_cancel_text("".into());
    WORK.with(|c| *c.borrow_mut() = Some(Work::default()));
    if !crate::intent::save_file(&dir.join(OUT), &name, tv) {
        finish_work();
        close();
        message(&t("建立備份"), &t("無法開啟系統的儲存畫面。"));
        return;
    }
    let (dir, weak) = (dir.to_path_buf(), d.as_weak());
    let skipped = Cell::new(skipped);
    TICK.with(|t0| {
        t0.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || {
                let Some(r) = crate::intent::take_saved() else {
                    return;
                };
                finish_work();
                match r {
                    crate::intent::SavedAs::Done(saved) => {
                        note_backup(&dir, bytes);
                        crate::say!("備份：存好了（{bytes} 位元組）");
                        let saved = if saved.is_empty() {
                            name.clone()
                        } else {
                            saved
                        };
                        if let Some(d) = weak.upgrade() {
                            created(&d, &saved, bytes, &skipped.take(), tv);
                        }
                    }
                    crate::intent::SavedAs::Canceled => later_close(),
                    crate::intent::SavedAs::Failed(e) => {
                        crate::say!("備份：存不出去（{e}）");
                        later_close();
                        message(
                            &t("建立備份"),
                            &t("備份檔未能儲存。請確認儲存空間後再試一次。"),
                        );
                    }
                }
            },
        );
    });
}

/// 完成：檔名、大小、沒有放進去的檔。
fn created(d: &StudioBackupDialog, name: &str, bytes: u64, skipped: &[backup::Skipped], tv: bool) {
    d.set_busy(false);
    d.set_rows(ModelRc::default());
    d.set_total("".into());
    d.set_ask("".into());
    d.set_lead(name.into());
    let size = size_text(bytes);
    d.set_sub(
        if tv {
            tf(
                CTX,
                "備份已建立（{0}），儲存在下載（Download）/Karastella。",
                &[&size],
            )
        } else {
            tf(CTX, "備份已建立（{0}）。", &[&size])
        }
        .into(),
    );
    if !skipped.is_empty() {
        let list: Vec<&str> = skipped
            .iter()
            .map(|s| s.name.rsplit('/').next().unwrap_or(&s.name))
            .take(20)
            .collect();
        let text = tf(
            CTX,
            "{0} 個檔案過大或無法讀取，未放入備份：{1}",
            &[&skipped.len().to_string(), &list.join("、")],
        );
        d.set_warns(ModelRc::new(VecModel::from(vec![text.into()])));
    }
    d.set_hint(t("請將備份檔另外保存在其他裝置或雲端硬碟。").into());
    d.set_cancel_text("".into());
    d.set_ok_text(t("完成").into());
    d.set_can_ok(true);
    d.on_ok(later_close);
}

// ───────────────────────── 還原

/// 編輯器、打點畫面開著時不能還原：它們還拿著舊的內容，之後會寫回去。
fn editing_blocks(title: &str) -> bool {
    if crate::tap_screen::is_open() {
        message(title, &t("請先關閉打點畫面，再進行還原。"));
        return true;
    }
    #[cfg(kt_studio)]
    if crate::android::studio_open() {
        message(title, &t("請先關閉編輯器，再進行還原。"));
        return true;
    }
    let _ = title;
    false
}

/// 「從備份還原…」。
pub(crate) fn open_restore(dir: &Path) {
    if editing_blocks(&t("從備份還原")) || in_progress(&t("從備份還原")) {
        return;
    }
    let dir = dir.to_path_buf();
    if crate::intent::is_tv() {
        choose_on_tv(&dir);
        return;
    }
    crate::intent::pick_one(move |f| {
        if let Some(f) = f {
            check(&dir, f);
        }
    });
}

thread_local! {
    static ALLOWED: slint::Timer = slint::Timer::default();
}

/// 使用者去系統設定允許權限：允許了、回到這裡就接著列出備份檔（android-flows §3.3）；3 分鐘沒有回來就不等了。
fn when_allowed(dir: PathBuf) {
    let start = std::time::Instant::now();
    ALLOWED.with(|t0| {
        t0.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(500),
            move || {
                let late = start.elapsed() > std::time::Duration::from_secs(180);
                let ok = crate::intent::visible() != Some(false)
                    && crate::intent::all_files_access(false) == Some(true);
                if !ok && !late {
                    return;
                }
                ALLOWED.with(slint::Timer::stop);
                if ok {
                    let dir = dir.clone();
                    let _ = slint::invoke_from_event_loop(move || choose_on_tv(&dir));
                }
            },
        );
    });
}

/// 電視：列出「下載」裡的備份檔。
fn choose_on_tv(dir: &Path) {
    if crate::intent::all_files_access(false) != Some(true) {
        crate::shell::on_screen(
            crate::shell::Kind::Info,
            &t("從備份還原"),
            &t(
                "此裝置沒有選擇檔案的畫面。如需讀取「下載」資料夾中的備份檔，請允許「所有檔案」的存取權限；{app} 僅會讀取備份檔。允許之後返回此畫面，即會列出備份檔。",
            ),
            &[t("取消"), t("前往設定")],
            1,
            0,
            false,
            {
                let dir = dir.to_path_buf();
                move |i| {
                    if i == 1 {
                        crate::intent::all_files_access(true);
                        when_allowed(dir);
                    }
                }
            },
        );
        return;
    }
    let mut list: Vec<String> = sandbox::list_any(Path::new(TV_DIR))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.is_dir && e.name.to_lowercase().ends_with(backup::EXTENSION))
        .map(|e| e.name)
        .collect();
    // 檔名帶日期：新的在前
    list.sort_by(|a, b| b.cmp(a));
    if list.is_empty() {
        message(
            &t("從備份還原"),
            &t("「下載」的 Karastella 資料夾中沒有備份檔。請先將備份檔放到該資料夾。"),
        );
        return;
    }
    let Some(d) = dialog(dir, &t("從備份還原")) else {
        return;
    };
    d.set_ask(t("請選擇備份檔：").into());
    d.set_pick_one(true);
    d.set_ok_text(t("繼續").into());
    let rows = Rc::new(VecModel::from(
        list.iter()
            .enumerate()
            .map(|(i, n)| BackupRow {
                name: n.into(),
                note: "".into(),
                size: sandbox::file_size_any(&Path::new(TV_DIR).join(n))
                    .map_or(String::new(), size_text)
                    .into(),
                on: i == 0,
                enabled: true,
            })
            .collect::<Vec<_>>(),
    ));
    d.set_rows(ModelRc::from(rows.clone()));
    let r2 = rows.clone();
    d.on_toggled(move |k| {
        for i in 0..r2.row_count() {
            if let Some(mut r) = r2.row_data(i) {
                r.on = usize::try_from(k) == Ok(i);
                r2.set_row_data(i, r);
            }
        }
    });
    let dir = dir.to_path_buf();
    d.on_ok(move || {
        if let Some(r) = rows.iter().find(|r| r.on) {
            let (dir, p) = (dir.clone(), Path::new(TV_DIR).join(r.name.as_str()));
            // 換對話框：等這一輪回呼做完
            let _ = slint::invoke_from_event_loop(move || check(&dir, Picked::Path(p)));
        }
    });
    show(&d);
}

type File = std::io::BufReader<std::fs::File>;

struct Ready {
    file: backup::Opened<File>,
    plan: backup::Plan,
    bytes: u64,
}

/// 核對選好的檔、算會怎麼放回來。
fn check(dir: &Path, from: Picked) {
    let opened = match &from {
        Picked::Path(p) => in_opened(dir, p),
        Picked::Uri(..) => None,
    };
    // 同一份檔又送來一次（還停在確認的畫面）：位置相同，收掉前一個畫面時不可以刪
    if opened.is_some() && !working() {
        OPENED.with(|o| o.borrow_mut().take_if(|x| Some(&*x) == opened.as_ref()));
    }
    let Some(d) = dialog(dir, &t("從備份還原")) else {
        // 正在用的可能就是同名的那一份：留著，下次收到檔案時一起清
        if let Some(rel) = opened.filter(|r| OPENED.with(|o| o.borrow().as_ref() != Some(r))) {
            drop_opened(dir, rel);
        }
        return;
    };
    OPENED.with(|o| *o.borrow_mut() = opened);
    let mut step = begin(&d, &t("正在檢查備份檔…")).step();
    show(&d);
    let (d2, dir) = (dir.to_path_buf(), dir.to_path_buf());
    let name = match &from {
        Picked::Path(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Picked::Uri(name, _) => name.clone(),
    };
    run(
        move || -> Result<Ready, backup::Error> {
            let path = match from {
                Picked::Path(p) => p,
                Picked::Uri(_, uri) => {
                    // 不知道有多大：進度條先跑動畫（合計是 0）
                    let max = backup::Limits::default().total + (64 << 20);
                    let got = crate::intent::copy_in(&uri, &d2, Path::new(IN), max, |_| step(0, 0));
                    if !step(0, 0) {
                        return Err(backup::Error::Canceled);
                    }
                    got.map_err(|e| match e {
                        CopyError::Io(e) => backup::Error::Io(e),
                        CopyError::NotZip => backup::Error::NotBackup("not a zip".into()),
                        CopyError::Unopened => {
                            backup::Error::Changed("cannot open the document".into())
                        }
                    })?;
                    d2.join(IN)
                }
            };
            let bytes = sandbox::file_size_any(&path)?;
            let f = std::io::BufReader::new(sandbox::open_read_any(&path)?);
            let mut file = backup::open(f, backup::Limits::default(), &mut step)?;
            let folders = Folders::open(&d2)?;
            let app = this_app();
            let all = Item::ALL.into_iter().collect();
            let plan = backup::plan(&mut file, &folders.places(), &app, &all, &mut step)?;
            Ok(Ready { file, plan, bytes })
        },
        move |r| {
            finish_work();
            match r {
                Ok(r) => confirm(&d, &dir, &name, r),
                Err(e) => {
                    failed(&t("從備份還原"), &e);
                }
            }
        },
    );
}

fn confirm(d: &StudioBackupDialog, dir: &Path, name: &str, r: Ready) {
    let m = &r.file.manifest;
    d.set_busy(false);
    d.set_lead(name.into());
    let when = parse_utc(&m.created_at)
        .map(crate::codes::local_text)
        .unwrap_or_else(|| m.date().to_string());
    d.set_sub(
        tf(
            CTX,
            "建立時間 {0}，版本 {1}，{2}。檔案檢查完成。",
            &[&when, &m.app.version, &size_text(r.bytes)],
        )
        .into(),
    );
    d.set_ok_text(t("還原").into());
    d.set_warns(ModelRc::new(VecModel::from(
        warnings(&r)
            .into_iter()
            .map(Into::into)
            .collect::<Vec<slint::SharedString>>(),
    )));
    d.set_hint(t("目前的資料會先另存一份，可以在設定的「備份與還原」復原。").into());
    let shown: Vec<&[Item]> = ROWS
        .into_iter()
        .filter(|row| row.iter().any(|i| r.file.items.contains_key(i)))
        .collect();
    let rows = Rc::new(VecModel::from(
        shown
            .iter()
            .map(|row| {
                let states: Vec<&backup::ItemState> =
                    row.iter().filter_map(|i| r.file.items.get(i)).collect();
                let ok = states.iter().any(|s| !s.files.is_empty());
                BackupRow {
                    name: row_name(row, |i| r.file.items.get(&i).map_or(0, |s| s.count)).into(),
                    note: plan_note(row, &r).into(),
                    size: size_text(states.iter().map(|s| s.bytes()).sum()).into(),
                    on: ok,
                    enabled: ok,
                }
            })
            .collect::<Vec<_>>(),
    ));
    let (r2, w) = (rows.clone(), d.as_weak());
    wire_rows(d, &rows, move || {
        if let Some(d) = w.upgrade() {
            d.set_can_ok(r2.iter().any(|r| r.on));
        }
    });
    let ready = Cell::new(Some(r));
    let (dir, w) = (dir.to_path_buf(), d.as_weak());
    d.on_ok(move || {
        if let (Some(d), Some(r)) = (w.upgrade(), ready.take()) {
            put_back(&d, &dir, r, chosen(&rows, &shown));
        }
    });
}

fn workdir_text(w: &str) -> String {
    tf(
        CTX,
        "將保留目前的工作資料夾，不套用備份中的「{0}」。如需變更，請使用編輯器的「檔案 ▸ 工作目錄」。",
        &[w],
    )
}

/// 還原之前要先知道的事。
fn warnings(r: &Ready) -> Vec<String> {
    let m = &r.file.manifest;
    let mut out = Vec::new();
    if !m.folders.is_empty() {
        out.push(tf(
            CTX,
            "還原後需要重新選擇音樂或歌詞資料夾：{0}",
            &[&m.folders.join("、")],
        ));
    }
    if !m.plugins.is_empty() {
        let names: Vec<&str> = m.plugins.iter().map(|p| p.name.as_str()).collect();
        out.push(tf(CTX, "格式外掛需要重新安裝：{0}", &[&names.join("、")]));
    }
    if !r.plan.folders.is_empty() {
        out.push(tf(
            CTX,
            "備份中的下列資料夾設定將不套用，還原後可在設定中重新選擇：{0}",
            &[&r.plan.folders.join("、")],
        ));
    }
    if let Some(w) = &r.plan.workdir {
        out.push(workdir_text(w));
    }
    if r.plan.recalibrate {
        out.push(t(
            "此備份來自其他裝置：將保留此裝置的延遲校正。還原後請重新進行延遲校正。",
        ));
    }
    if !r.plan.names.is_empty() {
        let list: Vec<String> = r
            .plan
            .names
            .iter()
            .take(10)
            .map(|(a, b)| format!("{a} → {b}"))
            .collect();
        out.push(tf(
            CTX,
            "{0} 個檔案的名稱會調整：{1}",
            &[&r.plan.names.len().to_string(), &list.join("、")],
        ));
    }
    // 放不了的：備份檔裡毀損的，加上這台裝置上放不了、不能合併的
    let bad: Vec<&str> = r
        .file
        .items
        .values()
        .flat_map(|s| s.bad.iter().map(|(n, _)| n.as_str()))
        .chain(r.plan.blocked.iter().map(String::as_str))
        .collect();
    if !bad.is_empty() {
        out.push(tf(
            CTX,
            "{0} 個檔案無法還原：{1}。可能是備份中的檔案已毀損，或此裝置上的同一份資料已毀損、由較新的版本儲存。",
            &[
                &bad.len().to_string(),
                &bad.iter().take(10).copied().collect::<Vec<_>>().join("、"),
            ],
        ));
    }
    if !m.unknown.is_empty() {
        out.push(t("備份中有此版本無法辨識的項目，將略過。"));
    }
    out
}

/// 這一列會怎麼放回來。
fn plan_note(row: &[Item], r: &Ready) -> String {
    let sum = |f: fn(&backup::ItemPlan) -> usize| -> usize {
        row.iter().filter_map(|i| r.plan.items.get(i)).map(f).sum()
    };
    let bad: usize = row
        .iter()
        .filter_map(|i| r.file.items.get(i))
        .map(|s| s.bad.len())
        .sum::<usize>()
        + sum(|p| p.blocked);
    let mut out = Vec::new();
    if row[0] == Item::Settings {
        out.push(t("會取代目前的設定"));
    } else if sum(|p| p.merged) > 0 {
        out.push(t("與現有的合併"));
    }
    for (n, text) in [
        (sum(|p| p.renamed), "{0} 個與現有的檔案同名，兩份都會保留"),
        (sum(|p| p.missing), "{0} 筆的音檔不在此裝置上"),
        (bad, "{0} 個檔案無法還原，將略過"),
    ] {
        if n > 0 {
            out.push(tf(CTX, text, &[&n.to_string()]));
        }
    }
    out.join("\n")
}

/// 清單裡的時間（`2000-01-01T00:00:00Z`）→ 1970 年起的秒數。
fn parse_utc(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + n(11..13)? * 3_600 + n(14..16)? * 60 + n(17..19)?)
}

fn put_back(d: &StudioBackupDialog, dir: &Path, r: Ready, select: BTreeSet<Item>) {
    if !crate::restoring::start() {
        return;
    }
    let mut step = begin(d, &t("正在還原…")).step();
    let (d2, dir) = (dir.to_path_buf(), dir.to_path_buf());
    let todo = Todo {
        folders: r.file.manifest.folders.clone(),
        remote: if select.contains(&Item::Settings) {
            r.plan.folders.clone()
        } else {
            Vec::new()
        },
        workdir: r
            .plan
            .workdir
            .clone()
            .filter(|_| select.contains(&Item::Settings)),
        calibrate: r.plan.recalibrate && select.contains(&Item::Settings),
    };
    let dlg = d.clone_strong();
    run(
        move || -> Result<(), backup::Error> {
            let _alone = crate::restoring::alone();
            put_back_unfinished(&d2)?;
            let folders = Folders::open(&d2)?;
            let app = this_app();
            let mut file = r.file;
            backup::restore(
                &mut file,
                &folders.places(),
                &app,
                &select,
                SystemTime::now(),
                &mut step,
            )
            .map(|_| ())
        },
        move |r| {
            finish_work();
            match r {
                Ok(()) => {
                    crate::say!("備份：還原好了");
                    restored(&dlg, &dir, &todo);
                }
                Err(e) => {
                    crate::restoring::end();
                    failed(&t("從備份還原"), &e);
                }
            }
        },
    );
}

/// 還原之後要使用者自己做的。
struct Todo {
    folders: Vec<String>,
    remote: Vec<String>,
    workdir: Option<String>,
    calibrate: bool,
}

thread_local! {
    /// 啟動時退回了上次沒做完的還原（或退不回去），還沒告訴使用者
    static RECOVERED: RefCell<Option<Result<Option<usize>, backup::Error>>> =
        const { RefCell::new(None) };
    /// 畫面重建之後接著開選歌清單（重新選擇資料夾）
    static THEN_BROWSE: Cell<bool> = const { Cell::new(false) };
}

/// 還原完成：要接著做的事；關掉之後才重建畫面。
fn restored(d: &StudioBackupDialog, dir: &Path, todo: &Todo) {
    // 記在記憶體裡的舊資料現在就放掉：這個畫面還開著時換歌，舊的播放清單會寫回去蓋掉剛還原的
    drop_old(dir);
    d.set_busy(false);
    d.set_rows(ModelRc::default());
    d.set_total("".into());
    d.set_hint("".into());
    d.set_sub("".into());
    d.set_lead(t("還原完成。").into());
    let folders: Vec<String> = todo.folders.iter().chain(&todo.remote).cloned().collect();
    let mut warns = Vec::new();
    if !folders.is_empty() {
        warns.push(tf(
            CTX,
            "請重新選擇資料夾：{0}。音樂資料夾在選歌清單加入，歌詞資料夾在設定的「歌詞探索」加入。",
            &[&folders.join("、")],
        ));
    }
    if let Some(w) = &todo.workdir {
        warns.push(workdir_text(w));
    }
    if todo.calibrate {
        warns.push(t("請在設定重新進行延遲校正。"));
    }
    d.set_warns(ModelRc::new(VecModel::from(
        warns
            .into_iter()
            .map(Into::into)
            .collect::<Vec<slint::SharedString>>(),
    )));
    let finish = {
        let dir = dir.to_path_buf();
        Rc::new(move |browse: bool| {
            THEN_BROWSE.with(|c| c.set(browse));
            let dir = dir.clone();
            let _ = slint::invoke_from_event_loop(move || {
                close();
                reload(&dir);
            });
        })
    };
    let done = finish.clone();
    crate::window_stack::on_close(d, move || {
        done(false);
        slint::CloseRequestResponse::HideWindow
    });
    if folders.is_empty() {
        d.set_cancel_text("".into());
        d.set_ok_text(t("完成").into());
        d.on_ok(move || finish(false));
    } else {
        d.set_cancel_text(t("稍後再選").into());
        d.set_ok_text(t("選歌…").into());
        let later = finish.clone();
        d.on_cancel(move || later(false));
        d.on_ok(move || finish(true));
    }
    d.set_can_ok(true);
}

/// 「復原上次的還原」。
pub(crate) fn undo(dir: &Path) {
    if editing_blocks(&t("復原上次的還原")) || in_progress(&t("復原上次的還原")) {
        return;
    }
    let Some(j) = last_restore(dir).filter(|j| j.done) else {
        return;
    };
    let at = parse_utc(&j.at).map_or(j.at, crate::codes::local_text);
    let dir = dir.to_path_buf();
    crate::shell::on_screen(
        crate::shell::Kind::Question,
        &t("復原上次的還原"),
        &tf(
            CTX,
            "還原時間：{0}\n\n設定、播放清單的位置、每首歌記住的設定與讀音表將回復為還原之前的狀態，之後的變更將會遺失。還原時加入的檔案將移除；之後修改過的檔案將保留。",
            &[&at],
        ),
        &[t("取消"), t("復原")],
        1,
        0,
        false,
        move |i| {
            // 問的時候又送來一份備份檔、已經開始還原：那一個先做完
            if i != 1 || in_progress(&t("復原上次的還原")) || !crate::restoring::start() {
                return;
            }
            let (d2, dir) = (dir.clone(), dir.clone());
            run(
                // 啟動時的退回不能卡住，資料夾開不了也照做；這裡是使用者按的，可以晚點再做：都開得了才開始
                move || {
                    let _alone = crate::restoring::alone();
                    let f = Folders::of_last(&d2)?;
                    if !f.all_open() {
                        return Ok(None);
                    }
                    backup::undo(&f.places()).map(Some)
                },
                move |r| match r {
                    Ok(None) => {
                        crate::restoring::end();
                        message(
                            &t("復原上次的還原"),
                            &t(
                                "無法開啟還原時使用的資料夾，未做任何變更。請確認記憶卡已插入、存取權限已允許，再試一次。",
                            ),
                        );
                    }
                    Ok(Some(left)) => {
                        crate::say!("備份：復原了上次的還原，留著 {left} 個改過的檔");
                        reload(&dir);
                        if left == 0 {
                            crate::intent::toast(&t("已復原。"));
                        } else {
                            crate::intent::toast(&tf(
                                CTX,
                                "已復原。保留還原之後修改過的檔案：{0} 個。",
                                &[&left.to_string()],
                            ));
                        }
                    }
                    Err(e) => {
                        crate::restoring::end();
                        failed(&t("復原上次的還原"), &e);
                    }
                },
            );
        },
    );
}

// ───────────────────────── 第一次打開、用 App 開啟備份檔

thread_local! {
    static START: RefCell<Option<StudioStartCard>> = const { RefCell::new(None) };
    /// 從檔案管理員、分享送來的備份檔：畫面好了才打開
    static SENT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// 這次是帶著歌曲或歌詞打開的：不出「開始使用」（會蓋住正在播的那首），下次再出
    static NO_CARD: Cell<bool> = const { Cell::new(false) };
}

/// 送來的檔裡有備份檔：拿出來留著（[`on_ready`] 打開），其他的照舊。
pub(crate) fn take_sent(saved: &mut Vec<PathBuf>) -> bool {
    let is = |p: &PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(backup::EXTENSION))
    };
    let Some(i) = saved.iter().position(is) else {
        return false;
    };
    let p = saved.remove(i);
    saved.retain(|p| !is(p));
    SENT.with(|s| *s.borrow_mut() = Some(p));
    true
}

pub(crate) fn no_start_card() {
    NO_CARD.with(|c| c.set(true));
}

/// 主畫面好了（每次重建都叫）：打開送來的備份檔、接著選資料夾，或第一次打開時的卡片。
pub(crate) fn on_ready(ui: &crate::LyricsView, dir: &Path) {
    let (weak, dir) = (ui.as_weak(), dir.to_path_buf());
    slint::Timer::single_shot(std::time::Duration::from_millis(400), move || {
        let Some(ui) = weak.upgrade() else { return };
        match RECOVERED.with(|r| r.borrow_mut().take()) {
            Some(Ok(Some(0))) => {
                crate::intent::toast(&t("上次的還原未完成，資料已回復到還原之前。"));
            }
            Some(Ok(Some(n))) => message(
                &t("從備份還原"),
                &tf(
                    CTX,
                    "上次的還原未完成，設定已回復到還原之前。有 {0} 個還原時加入的檔案未移除。",
                    &[&n.to_string()],
                ),
            ),
            Some(Err(_)) => message(
                &t("從備份還原"),
                &t(
                    "上次的還原未完成，且無法完全回復。請確認儲存空間後重新啟動 {app}，屆時將再次嘗試。",
                ),
            ),
            _ => {}
        }
        if let Some(p) = SENT.with(|s| s.borrow_mut().take()) {
            if editing_blocks(&t("從備份還原")) {
                if let Some(rel) = in_opened(&dir, &p) {
                    drop_opened(&dir, rel);
                }
            } else {
                check(&dir, Picked::Path(p));
            }
        } else if THEN_BROWSE.with(|c| c.replace(false)) {
            ui.global::<crate::Player>().invoke_open_browse();
        } else if !NO_CARD.with(Cell::get) && first_time(&dir) {
            start_card(&ui, &dir);
        }
    });
}

/// 還沒有選過歌曲，也還沒看過這張卡片。
fn first_time(dir: &Path) -> bool {
    let Ok(cd) = ConfigDir::open(dir, false) else {
        return false;
    };
    !sandbox::exists_any(&dir.join("records/player.json"))
        && !files::load_ui_state(&cd, SystemTime::now())
            .state
            .contains_key("started")
}

fn start_card(ui: &crate::LyricsView, dir: &Path) {
    let Ok(d) = StudioStartCard::new() else {
        return;
    };
    d.set_heading(t("開始使用").into());
    d.set_body(t("選擇音樂，或從備份還原之前的設定、歌詞與進度。").into());
    d.set_pick_text(t("選歌…").into());
    d.set_restore_text(t("從備份還原…").into());
    d.set_hint(t("不會自動搜尋或還原備份。").into());
    remember(dir, "started", serde_json::Value::Bool(true));
    let gone = || {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(d) = START.with(|s| s.borrow_mut().take()) {
                let _ = crate::window_stack::hide(&d);
            }
        });
    };
    crate::window_stack::on_close(&d, move || {
        gone();
        slint::CloseRequestResponse::HideWindow
    });
    let weak = ui.as_weak();
    d.on_pick(move || {
        gone();
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<crate::Player>().invoke_open_browse();
            }
        });
    });
    let dir = dir.to_path_buf();
    d.on_restore(move || {
        gone();
        let dir = dir.clone();
        let _ = slint::invoke_from_event_loop(move || open_restore(&dir));
    });
    if crate::window_stack::show(&d).is_ok() {
        START.with(|s| *s.borrow_mut() = Some(d));
    }
}

/// 播放器的「關於」：版本與署名，加上移除 App 之前先備份的提醒。
pub(crate) fn about(text: &str) {
    let Ok(dir) = std::env::current_dir() else {
        return;
    };
    crate::shell::on_screen(
        crate::shell::Kind::Info,
        &t("關於 {app}"),
        &format!("{text}\n\n{}", t("移除 App 之前，請先建立備份。")),
        &[t("關閉"), t("建立備份…")],
        0,
        0,
        false,
        move |i| {
            if i == 1 {
                open_create(&dir);
            }
        },
    );
}

/// 設定、清單都換過了：設定頁還沒套用的不要了，清單重讀，畫面重建（設定頁跟著關掉）。
fn reload(dir: &Path) {
    crate::settings_ui::host::set_draft(None);
    crate::player_ui::after_restore(dir);
    // 清單已經是放回來的那一份：可以寫了
    crate::restoring::end();
    // 還原的字型：重建畫面之前註冊好
    crate::android::register_user_fonts(dir);
    crate::android::rebuild();
}

fn drop_old(dir: &Path) {
    crate::settings_ui::host::set_draft(None);
    let _ = crate::player_ui::restore(dir);
}
