//! Studio Rust 版的自動存檔與「執行中」記號——沒有畫面的部分（design/dialogs §3.2；
//! Qt 版 `apps/karastella_studio/autosave.py` 的 `Autosaver`）。復原清單（D13）在 `studio_recovery`。
//!
//! - 每隔 `general.autosave_minutes` 分鐘（預設 2；1～60 以外照預設）把有未存變更的文件寫到工作目錄的
//!   `autosave/<工作階段 id>.kstproj`（核心 `project::autosave`；同一個工作階段改名取代同一份，不覆寫專案檔）。
//!   主執行緒只取快照（[`Autosaver::plan`]），寫檔在背景執行緒（[`write_snapshot`]）。檔案格式和 Qt 版同一份：
//!   Qt 版的復原清單列得出 Rust 版寫的，反過來也是。
//! - 打點中延後，離開打點才寫（tap-flow §1.2）。只能檢視的文件、沒有工作目錄時不寫。
//! - 正常存檔成功、換文件（開別的、新增、關閉）或正常結束時，刪掉這個工作階段的那一份；寫到一半時文件已存好或換掉，
//!   寫完的那一份就刪掉（[`Autosaver::written`] 回報要刪的）。換過工作目錄後，舊位置的唯讀不刪（在沙箱外）。
//! - 「執行中」記號：啟動時寫、正常結束時清（核心 `settings::files::mark_running`／`clear_running`）；啟動時已經在
//!   ＝上次沒有正常結束。
//!
//! 這一層只做決定與寫、刪；計時器、打點狀態、目前的文件由主視窗給（`studio_app.rs`）。

use std::path::{Path, PathBuf};

use karastella_core::edit::session::Session;
use karastella_core::project::autosave::{self, AutosaveInfo, Origin};
use karastella_core::project::{Limits, Project};
use karastella_core::sandbox::{Policy, RemoveOp, Sandbox};
use karastella_core::settings::Layer;

/// 預設的間隔（分鐘；Qt 版 `DEFAULT_MINUTES`）。
pub const DEFAULT_MINUTES: u32 = 2;
/// 設定可以用的範圍（分鐘；Qt 版 `MINUTES_RANGE`）。
pub const MINUTES_RANGE: (u32, u32) = (1, 60);

/// 設定檔的 `general.autosave_minutes`；沒設或超出範圍時照預設。
#[must_use]
pub fn interval_minutes(layer: Option<&Layer>) -> u32 {
    let v = layer.and_then(|l| l.get(&["general", "autosave_minutes"]));
    match v {
        Some(karastella_core::settings::Value::Int(n)) => u32::try_from(*n)
            .ok()
            .filter(|m| (MINUTES_RANGE.0..=MINUTES_RANGE.1).contains(m))
            .unwrap_or(DEFAULT_MINUTES),
        _ => DEFAULT_MINUTES,
    }
}

/// 原來的檔：從沒存過的是 [`Origin::None`]；`.kstproj`（與改名前的 `.ktnproj`）是專案，其他是歌詞檔（Qt 版 `origin_of`）。
#[must_use]
pub fn origin_of(path: Option<&Path>) -> Origin {
    match path {
        None => Origin::None,
        Some(p) if karastella_core::project::is_project_path(p) => Origin::Project(p.to_path_buf()),
        Some(p) => Origin::Lyrics(p.to_path_buf()),
    }
}

/// 這一刻要做什麼（[`Autosaver::plan`] 的結果）。
#[derive(Debug)]
pub enum Step {
    /// 不用動
    Nothing,
    /// 打點中：離開打點時再試（[`Autosaver::settled`]）
    Deferred,
    /// 復原回到「和存檔一樣」：先前寫的那一份不需要了，刪掉（路徑, 寫的時候的工作目錄）
    Remove(PathBuf, PathBuf),
    /// 在背景寫這份快照（裝箱：快照比其他變體大很多）
    Write(Box<Job>),
}

/// 一次背景寫檔要的東西（快照在主執行緒取好；寫完把 `generation`、`revision` 交回 [`Autosaver::written`]）。
#[derive(Debug)]
pub struct Job {
    pub project: Project,
    pub name: String,
    pub workdir: PathBuf,
    pub generation: u64,
    pub revision: u64,
}

/// 一個 Studio 視窗的自動存檔狀態（Qt 版 `Autosaver`）。
#[derive(Debug)]
pub struct Autosaver {
    /// 這個工作階段的 id（換文件時換新的；復原的文件沿用那一份的）
    pub session_id: String,
    /// 這個工作階段寫過的那一份：(路徑, 寫的時候的工作目錄)
    file: Option<(PathBuf, PathBuf)>,
    /// 寫過的文件版本（同一個版本不重寫）
    written: Option<u64>,
    writing: bool,
    deferred: bool,
    /// 存檔、換文件時加一：寫到一半的那一份回來時已經過時，就刪掉
    generation: u64,
}

impl Default for Autosaver {
    fn default() -> Self {
        Self::new()
    }
}

impl Autosaver {
    #[must_use]
    pub fn new() -> Self {
        Self {
            session_id: autosave::new_session_id(),
            file: None,
            written: None,
            writing: false,
            deferred: false,
            generation: 0,
        }
    }

    /// 計時器到了（Qt 版 `tick`）：`session`、`path` 是目前的文件與它的檔，`tapping` 是不是打點中，`workdir` 是能用的工作目錄。
    pub fn plan(
        &mut self,
        session: Option<&Session>,
        path: Option<&Path>,
        tapping: bool,
        workdir: Option<&Path>,
    ) -> Step {
        let Some(s) = session else {
            return Step::Nothing;
        };
        if !s.dirty() && self.file.is_some() && !self.writing {
            // 復原回到「和存檔一樣」：先前寫的那一份已經不需要（和 Qt 版相同）
            return match self.discard_own() {
                Some((p, w)) => Step::Remove(p, w),
                None => Step::Nothing,
            };
        }
        if !s.dirty() || s.read_only().is_some() || self.written == Some(s.revision()) {
            return Step::Nothing;
        }
        if tapping {
            self.deferred = true;
            return Step::Deferred;
        }
        if self.writing {
            return Step::Nothing;
        }
        let Some(wd) = workdir else {
            // 工作目錄不能用：要寫檔的功能都停用，狀態列已經寫明（dialogs §1）
            return Step::Nothing;
        };
        let info = AutosaveInfo {
            session_id: self.session_id.clone(),
            origin: origin_of(path),
            saved_at: karastella_core::settings::files::rfc3339(std::time::SystemTime::now()),
        };
        self.writing = true;
        Step::Write(Box::new(Job {
            project: s.project_snapshot(Some(info)),
            name: autosave::file_name(&self.session_id),
            workdir: wd.to_path_buf(),
            generation: self.generation,
            revision: s.revision(),
        }))
    }

    /// 背景寫完了（Qt 版 `done`）。回傳要刪的（寫的時候文件已經存好或換掉，這一份不需要）。
    pub fn written(
        &mut self,
        job_generation: u64,
        revision: u64,
        path: PathBuf,
        workdir: PathBuf,
    ) -> Option<(PathBuf, PathBuf)> {
        self.writing = false;
        if job_generation != self.generation {
            return Some((path, workdir));
        }
        self.written = Some(revision);
        self.file = Some((path, workdir));
        None
    }

    /// 背景寫失敗了（主視窗在狀態列寫原因）。
    pub fn failed(&mut self) {
        self.writing = false;
    }

    /// 離開打點：先前延後的，現在要不要寫（呼叫端接著呼叫 [`Self::plan`]）。
    pub fn settled(&mut self) -> bool {
        std::mem::take(&mut self.deferred)
    }

    /// 這個工作階段的那一份不需要了（正常存檔、正常關閉文件、結束）：回傳要刪的（路徑, 寫的時候的工作目錄）。
    pub fn discard_own(&mut self) -> Option<(PathBuf, PathBuf)> {
        self.generation += 1;
        self.written = None;
        self.file.take()
    }

    /// 換了文件（開別的、新增、關閉）：刪掉先前那一份、換新的工作階段 id。回傳要刪的。
    pub fn session_changed(&mut self) -> Option<(PathBuf, PathBuf)> {
        let old = self.discard_own();
        self.deferred = false;
        self.session_id = autosave::new_session_id();
        old
    }

    /// 從自動存檔復原的文件，那一份在目前的工作目錄：沿用它的工作階段 id，之後的自動存檔取代它、存檔後清掉
    /// （Qt 版 `take_adopted`）。要在換文件（[`Self::session_changed`]）之後叫。
    pub fn adopt(&mut self, session_id: String, path: PathBuf, workdir: PathBuf) {
        self.session_id = session_id;
        self.written = None;
        self.file = Some((path, workdir));
    }

    /// 這個工作階段目前寫著的那一份（測試、記錄用）。
    #[must_use]
    pub fn file(&self) -> Option<&Path> {
        self.file.as_ref().map(|f| f.0.as_path())
    }
}

fn policy(config_dir: Option<&Path>) -> Policy {
    Policy {
        config_dir: config_dir.map(Path::to_path_buf),
        broad_confirmed: true,
        ..Policy::default()
    }
}

/// 清掉上次寫到一半就中斷留下的暫存檔（sandbox-paths §3.2）：設定資料夾、工作目錄的最上層與 `dirs`（最近存過檔的資料夾）。
/// 會列資料夾，在背景執行緒叫。
pub fn sweep_temps(workdir: Option<&Path>, config_dir: Option<&Path>, dirs: &[PathBuf]) {
    use karastella_core::sandbox::{ConfigDir, sweep_temps};
    let own = config_dir
        .and_then(|d| ConfigDir::open(d, false).ok())
        .map_or(0, |d| d.sweep_temps());
    let work = workdir.map_or(0, |w| sweep_temps(w, &policy(config_dir), dirs));
    if own + work > 0 {
        println!(
            "暫存檔：清掉 {} 個（設定 {own}、工作目錄 {work}）",
            own + work
        );
    }
}

/// 背景執行緒：把快照寫到 `workdir/autosave/<名字>`（沙箱；先寫暫存檔再改名取代同一份）。回傳寫到的路徑；
/// 失敗回（代碼, 說明）。
pub fn write_snapshot(job: &Job, config_dir: Option<&Path>) -> Result<PathBuf, (String, String)> {
    let dir = job.workdir.join(autosave::DIR);
    let dest = dir.join(&job.name);
    let bytes = job
        .project
        .write_to(&Limits::default(), Some(&dest))
        .map_err(|m| ("project.write".to_string(), m))?;
    let sandbox = Sandbox::open(&job.workdir, &policy(config_dir))
        .map_err(|e| (e.code.to_string(), e.to_string()))?;
    sandbox
        .create_dir_all(&dir)
        .map_err(|e| (e.code.to_string(), e.to_string()))?;
    sandbox
        .write_atomic(&dest, &bytes)
        .map_err(|e| (e.code.to_string(), e.to_string()))?;
    Ok(dest)
}

/// 刪掉一份自動存檔（沙箱的具名刪除，sandbox-paths §3.6）。寫的時候的工作目錄和目前的不同（換過工作目錄）、
/// 或檔已經不在時不刪：舊位置在沙箱外。
pub fn remove(
    path: &Path,
    written_in: &Path,
    current_workdir: Option<&Path>,
    config_dir: Option<&Path>,
) -> Result<(), (String, String)> {
    let Some(wd) = current_workdir else {
        return Ok(());
    };
    let same = match (std::fs::canonicalize(wd), std::fs::canonicalize(written_in)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same || !path.exists() {
        return Ok(());
    }
    let Some(name) = path.file_name() else {
        return Ok(());
    };
    let sandbox =
        Sandbox::open(wd, &policy(config_dir)).map_err(|e| (e.code.to_string(), e.to_string()))?;
    sandbox
        .remove(&RemoveOp::AutosaveFile(PathBuf::from(name)))
        .map_err(|e| (e.code.to_string(), e.to_string()))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    /// 有未存變更的空文件（「從自動存檔復原」的標記一樣算未存變更）。
    fn dirty_session() -> Session {
        let mut s = Session::new_empty();
        s.mark_recovered();
        s
    }

    #[test]
    fn interval_follows_the_setting_within_range() {
        assert_eq!(interval_minutes(None), DEFAULT_MINUTES);
    }

    #[test]
    fn origin_is_project_lyrics_or_none() {
        assert_eq!(origin_of(None), Origin::None);
        assert!(matches!(
            origin_of(Some(Path::new("a/b.KTNPROJ"))),
            Origin::Project(_)
        ));
        assert!(matches!(
            origin_of(Some(Path::new("a/b.lrc"))),
            Origin::Lyrics(_)
        ));
    }

    #[test]
    fn plan_writes_only_dirty_documents_and_defers_while_tapping() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("studio-autosave")
            .join(std::process::id().to_string());
        std::fs::create_dir_all(&dir).expect("暫存資料夾");
        let mut a = Autosaver::new();
        // 沒改過：不寫
        assert!(matches!(
            a.plan(Some(&Session::new_empty()), None, false, Some(&dir)),
            Step::Nothing
        ));
        let s = dirty_session();
        // 打點中：延後；離開打點時要重試
        assert!(matches!(
            a.plan(Some(&s), None, true, Some(&dir)),
            Step::Deferred
        ));
        assert!(a.settled() && !a.settled());
        // 沒有工作目錄：不寫
        assert!(matches!(a.plan(Some(&s), None, false, None), Step::Nothing));
        let Step::Write(job) = a.plan(Some(&s), None, false, Some(&dir)) else {
            panic!("該寫了");
        };
        // 寫的時候不重複排
        assert!(matches!(
            a.plan(Some(&s), None, false, Some(&dir)),
            Step::Nothing
        ));
        let path = write_snapshot(&job, None).expect("寫得出去");
        assert!(path.starts_with(dir.join(autosave::DIR)));
        assert!(
            a.written(job.generation, job.revision, path.clone(), dir.clone())
                .is_none()
        );
        assert_eq!(a.file(), Some(path.as_path()));
        // 同一個版本不重寫
        assert!(matches!(
            a.plan(Some(&s), None, false, Some(&dir)),
            Step::Nothing
        ));
        // 寫出來的那一份讀得回 work.autosave（Qt 版的復原清單照這個列）
        let bytes = std::fs::read(&path).expect("讀得回");
        let info = autosave::peek(&bytes, &Limits::current())
            .expect("看得懂")
            .expect("有 work.autosave");
        assert_eq!(info.session_id, a.session_id);
        assert_eq!(info.origin, Origin::None);
        // 正常存檔：回傳要刪的，刪得掉
        let (p, w) = a.discard_own().expect("有寫過的");
        remove(&p, &w, Some(&dir), None).expect("刪得掉");
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_that_returns_after_the_document_changed_is_removed() {
        let mut a = Autosaver::new();
        let s = dirty_session();
        let dir = PathBuf::from("wd");
        let Step::Write(job) = a.plan(Some(&s), None, false, Some(&dir)) else {
            panic!("該寫了");
        };
        let old_id = a.session_id.clone();
        assert!(a.session_changed().is_none());
        assert_ne!(a.session_id, old_id);
        let stale = a.written(
            job.generation,
            job.revision,
            PathBuf::from("wd/autosave/x.ktnproj"),
            dir.clone(),
        );
        assert!(stale.is_some());
        assert!(a.file().is_none());
    }
}
