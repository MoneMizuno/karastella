//! 桌面歌詞與 Studio 的記錄檔（Qt 版 `karastella_qt/logs.py` 的 `Logger`；diagnostics §1.6、settings §8.10）：寫在工作目錄的
//! `logs/lyrics.log`、`logs/studio.log`，經核心的 [`LogFile`]（沙箱閘門、連續重複的合併、超過上限輪替）。
//!
//! - `[logging] lyrics`／`studio` 關掉（預設開）、還沒有工作目錄、工作目錄不在時不寫。
//! - 設定改了（工作目錄、開關、上限）才重開；一樣的不動。
//! - 寫不進去時不再寫，只說一次（[`Logger::on_failed`]：Studio 寫在狀態列、桌面歌詞顯示訊息；`log.write_failed`）。

use std::path::PathBuf;
use std::time::SystemTime;

use karastella_core::diag::{Diagnostic, Severity};
use karastella_core::log::LogFile;
use karastella_core::settings::{Layer, Value};

/// 照設定要寫的地方與上限。
#[derive(Clone, PartialEq, Eq, Debug)]
struct Want {
    workdir: PathBuf,
    max_mb: u64,
    keep: u32,
}

/// 照設定該不該寫、寫在哪（不寫回 None）。
fn want(layer: Option<&Layer>, app: &str) -> Option<Want> {
    let l = layer?;
    if matches!(l.get(&["logging", app]), Some(Value::Bool(false))) {
        return None;
    }
    let workdir = match l.get(&["general", "workdir"]) {
        Some(Value::Str(w)) if !w.is_empty() => PathBuf::from(w),
        // Android 的 Studio 沒設定工作目錄時用 App 資料夾的 saved/（和存檔同一個）
        #[cfg(all(target_os = "android", kt_studio))]
        _ if app == "studio" => crate::studio_app::app_folder()?,
        _ => return None,
    };
    if !workdir.is_dir() {
        return None;
    }
    let int = |k: &str| match l.get(&["logging", k]) {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    };
    Some(Want {
        workdir,
        max_mb: u64::try_from(int("max_mb").unwrap_or(10).clamp(1, 100)).unwrap_or(10),
        keep: u32::try_from(int("keep_files").unwrap_or(5).clamp(1, 20)).unwrap_or(5),
    })
}

/// 分享記錄檔（Android：App 的資料夾多半打不開，改用系統的分享畫面）。編輯器寫在工作目錄、浮動歌詞寫在 App 資料夾
/// 或工作目錄；同名的取最近寫的那一份。回要顯示的一行字（`None`＝分享畫面打開了）。
#[cfg(target_os = "android")]
pub(crate) fn share(folders: &[PathBuf]) -> Option<String> {
    let newest = |name: &str| {
        folders
            .iter()
            .map(|d| d.join("logs").join(name))
            .filter_map(|p| {
                // 不跟著連結走：分享出去的一定是自己寫的檔
                let m = std::fs::symlink_metadata(&p).ok()?;
                (m.is_file() && m.len() > 0).then(|| (m.modified().ok(), p))
            })
            .max()
            .map(|(_, p)| p)
    };
    let files: Vec<PathBuf> = ["studio.log", "lyrics.log"]
        .into_iter()
        .filter_map(newest)
        .collect();
    if files.is_empty() {
        return Some(crate::tc("TapTablet", "", "尚無記錄檔。"));
    }
    match crate::intent::share_files(&crate::tc("TapTablet", "", "{app} 的記錄檔"), &files) {
        Ok(true) => None,
        Ok(false) => Some(crate::tc("TapTablet", "", "尚無記錄檔。")),
        Err(e) => {
            crate::say!("分享記錄檔：{e}");
            Some(crate::tc("TapTablet", "", "無法開啟分享畫面。"))
        }
    }
}

/// 寫不進去時叫的（參數是原因）。
type Tell = Box<dyn Fn(&str)>;

/// 一個程式的記錄檔（預設是桌面歌詞的）。
pub struct Logger {
    app: &'static str,
    file: Option<LogFile>,
    want: Option<Want>,
    failed_once: bool,
    /// 寫不進去時告訴你（只叫一次；Qt 版 `on_failed`）；還沒設好就先記著，設的時候補叫
    tell: Option<Tell>,
    untold: Option<String>,
}

impl Default for Logger {
    fn default() -> Logger {
        Logger::of("lyrics")
    }
}

#[cfg(kt_studio)]
thread_local! {
    /// Studio 的記錄檔（畫面執行緒；[`studio`]）
    static STUDIO: std::cell::RefCell<Logger> = std::cell::RefCell::new(Logger::of("studio"));
}

/// Studio 的記錄檔做一件事（開檔、記一則）。
#[cfg(kt_studio)]
pub fn studio(f: impl FnOnce(&mut Logger)) {
    STUDIO.with(|l| f(&mut l.borrow_mut()));
}

impl Logger {
    /// `app`：`lyrics` 或 `studio`（檔名與設定鍵）。
    #[must_use]
    pub fn of(app: &'static str) -> Logger {
        Logger {
            app,
            file: None,
            want: None,
            failed_once: false,
            tell: None,
            untold: None,
        }
    }

    /// 寫不進去時叫 `tell`（給人看的位置）；之前已經寫不進去的話現在就叫。裡面不可以再記東西。
    pub fn on_failed(&mut self, tell: impl Fn(&str) + 'static) {
        if let Some(d) = self.untold.take() {
            tell(&d);
        }
        self.tell = Some(Box::new(tell));
    }

    /// 照設定開（啟動時、設定改了之後）；和上次一樣就不動。
    pub fn configure(&mut self, layer: Option<&Layer>) {
        let w = want(layer, self.app);
        if w.is_some() && w == self.want && self.file.is_some() {
            return;
        }
        if w.is_none() && self.want.is_none() {
            return;
        }
        self.close();
        self.want.clone_from(&w);
        let Some(w) = w else {
            println!("記錄檔：不寫");
            return;
        };
        match LogFile::open(&w.workdir, self.app, w.max_mb, w.keep) {
            Ok(f) => {
                println!(
                    "記錄檔：{}",
                    f.folder().join(format!("{}.log", self.app)).display()
                );
                self.file = Some(f);
            }
            Err(e) => self.fail(&format!("{} {}", e.code, e.path.display())),
        }
    }

    /// 有沒有在寫。
    #[cfg(test)]
    #[must_use]
    pub fn active(&self) -> bool {
        self.file.is_some()
    }

    /// 記一則（`message` 是英文，diagnostics §4.3；`args` 是參數）。
    pub fn event(&mut self, severity: Severity, code: &str, message: &str, args: &[(&str, &str)]) {
        let mut d = Diagnostic::new(severity, code, message);
        for (k, v) in args {
            d = d.arg(k, *v);
        }
        self.write(&d);
    }

    /// 記一則診斷。
    pub fn write(&mut self, d: &Diagnostic) {
        let Some(f) = self.file.as_mut() else {
            return;
        };
        if let Err(e) = f.write(d, SystemTime::now()) {
            self.fail(&format!("{} {}", e.code, e.path.display()));
        }
    }

    fn fail(&mut self, detail: &str) {
        self.file = None;
        if !self.failed_once {
            self.failed_once = true;
            println!("記錄檔寫不進去：{detail}");
            match &self.tell {
                Some(f) => f(detail),
                None => self.untold = Some(detail.to_string()),
            }
        }
    }

    /// 把累積的重複寫出去、關檔。
    pub fn close(&mut self) {
        if let Some(mut f) = self.file.take() {
            let _ = f.flush(SystemTime::now());
        }
    }
}

impl Drop for Logger {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    fn layer(toml: &str) -> Layer {
        crate::songlyrics::parse_config(toml.as_bytes())
    }

    fn fresh(name: &str) -> PathBuf {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("tmp")
            .join("lyrics-logs")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn writes_json_lines_into_the_workdir_and_merges_repeats() {
        let wd = fresh("on");
        let w = wd.display().to_string().replace('\\', "/");
        let l = layer(&format!("[general]\nworkdir = \"{w}\"\n"));
        let mut g = Logger::default();
        g.configure(Some(&l));
        assert!(g.active());
        g.event(
            Severity::Warning,
            "overlay.hotkey_failed",
            "hotkey menu could not be registered",
            &[("hotkey", "menu"), ("reason", "taken")],
        );
        g.event(
            Severity::Warning,
            "overlay.hotkey_failed",
            "hotkey menu could not be registered",
            &[("hotkey", "menu"), ("reason", "taken")],
        );
        g.close();
        let text = std::fs::read_to_string(wd.join("logs").join("lyrics.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(first["code"], "overlay.hotkey_failed");
        assert_eq!(first["severity"], "warning");
        assert_eq!(first["args"]["reason"], "taken");
        let second: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(second["repeated"], 1);
    }

    #[test]
    fn a_log_that_cannot_be_written_is_told_once() {
        let wd = fresh("blocked");
        // 工作目錄裡已經有一個叫 logs 的檔：資料夾建不出來
        std::fs::write(wd.join("logs"), "x").unwrap();
        let w = wd.display().to_string().replace('\\', "/");
        let l = layer(&format!("[general]\nworkdir = \"{w}\"\n"));
        let mut g = Logger::default();
        g.configure(Some(&l));
        // 資料夾到第一次寫才建：這時才知道寫不進去
        let note = |g: &mut Logger| g.event(Severity::Info, "app.started", "started", &[]);
        note(&mut g);
        assert!(!g.active());
        // 畫面還沒好就失敗：設的時候補叫，之後不再叫
        let told: std::rc::Rc<std::cell::RefCell<Vec<String>>> = std::rc::Rc::default();
        let t = told.clone();
        g.on_failed(move |d| t.borrow_mut().push(d.to_string()));
        g.configure(None);
        g.configure(Some(&l));
        note(&mut g);
        assert!(!g.active());
        assert_eq!(told.borrow().len(), 1, "{:?}", told.borrow());
    }

    #[test]
    fn off_without_a_workdir_or_when_turned_off_and_reopens_on_change() {
        let wd = fresh("off");
        let w = wd.display().to_string().replace('\\', "/");
        let mut g = Logger::default();
        // 沒有設定、沒有工作目錄：不寫
        g.configure(None);
        assert!(!g.active());
        g.configure(Some(&layer("[overlay]\nfont_scale = 100\n")));
        assert!(!g.active());
        // 關掉：不寫、不建資料夾
        g.configure(Some(&layer(&format!(
            "[general]\nworkdir = \"{w}\"\n[logging]\nlyrics = false\n"
        ))));
        assert!(!g.active());
        g.event(
            Severity::Info,
            "overlay.lyrics_not_found",
            "no lyrics found",
            &[],
        );
        assert!(!wd.join("logs").exists());
        // 打開：開始寫
        g.configure(Some(&layer(&format!("[general]\nworkdir = \"{w}\"\n"))));
        assert!(g.active());
        g.event(
            Severity::Info,
            "overlay.lyrics_not_found",
            "no lyrics found",
            &[],
        );
        g.close();
        assert!(wd.join("logs").join("lyrics.log").is_file());
        // 工作目錄不在：不寫
        g.configure(Some(&layer("[general]\nworkdir = \"Z:/no/such/dir\"\n")));
        assert!(!g.active());
        assert!(!g.failed_once);
    }
}
