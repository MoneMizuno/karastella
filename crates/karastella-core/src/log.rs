//! 記錄檔（diagnostics §1.6；settings §8.10）：寫在工作目錄的 `logs/<程式>.log`，經沙箱閘門。
//!
//! - 一行一則 JSON：`t`（UTC 時間）、`severity`、`code`、`args`、`message`（英文）。
//! - 同一個代碼、同樣的 args 連續出現時，在第一則之後 60 秒內的合併成一行 `repeated`（寫在程式裡、不開放設定）。
//! - 超過大小上限就輪替（[`Sandbox::append_log`]），保留的檔數照設定。
//! - 寫不進去時回錯誤，畫面提示一次（`log.write_failed`）；錯誤本身仍留在記憶體。

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::json;

use crate::diag::Diagnostic;
use crate::sandbox::{IoError, Policy, Sandbox};
use crate::settings::files::rfc3339;

/// 合併的時間窗（settings §8.10）。
pub const MERGE_WINDOW: Duration = Duration::from_secs(60);

struct Pending {
    code: String,
    args: String,
    first: SystemTime,
    repeats: u64,
}

/// 一個程式的記錄檔。
pub struct LogFile {
    sb: Sandbox,
    name: String,
    max_bytes: u64,
    keep: u32,
    last: Option<Pending>,
}

impl LogFile {
    /// `app` 是程式名（studio、lyrics；只能是小寫英文字母）；`max_mb`、`keep_files` 照設定（1～100、1～20）。
    pub fn open(
        workdir: &Path,
        app: &str,
        max_mb: u64,
        keep_files: u32,
    ) -> Result<LogFile, IoError> {
        if app.is_empty() || !app.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(IoError::new("io.invalid_name", Path::new(app), "app name"));
        }
        // 工作目錄已經選好、確認過：這裡不再要求確認根目錄等
        let policy = Policy {
            broad_confirmed: true,
            ..Policy::default()
        };
        Ok(LogFile {
            sb: Sandbox::open(workdir, &policy)?,
            name: format!("{app}.log"),
            max_bytes: max_mb.clamp(1, 100) * 1024 * 1024,
            keep: keep_files.clamp(1, 20),
            last: None,
        })
    }

    /// 記錄檔的資料夾（「開啟記錄檔位置」用）。
    pub fn folder(&self) -> std::path::PathBuf {
        self.sb.workdir().join("logs")
    }

    fn append(&self, line: &serde_json::Value) -> Result<(), IoError> {
        let mut text = line.to_string();
        text.push('\n');
        self.sb
            .append_log(&self.name, text.as_bytes(), self.max_bytes, self.keep)
    }

    /// 把累積的重複寫出去（有的話）。
    pub fn flush(&mut self, now: SystemTime) -> Result<(), IoError> {
        let Some(p) = self.last.take() else {
            return Ok(());
        };
        if p.repeats == 0 {
            return Ok(());
        }
        self.append(&json!({
            "t": rfc3339(now),
            "code": p.code,
            "repeated": p.repeats,
            "since": rfc3339(p.first),
        }))
    }

    /// 記一則（執行期記錄沒有 `at`，有也不寫）。
    pub fn write(&mut self, d: &Diagnostic, now: SystemTime) -> Result<(), IoError> {
        let args = serde_json::to_string(&d.args).unwrap_or_default();
        if let Some(p) = &mut self.last
            && p.code == d.code
            && p.args == args
            && now.duration_since(p.first).is_ok_and(|e| e < MERGE_WINDOW)
        {
            p.repeats += 1;
            return Ok(());
        }
        self.flush(now)?;
        let message: String = d
            .message
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        self.last = Some(Pending {
            code: d.code.clone(),
            args,
            first: now,
            repeats: 0,
        });
        self.append(&json!({
            "t": rfc3339(now),
            "severity": d.severity,
            "code": d.code,
            "args": d.args,
            "message": message,
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::diag::Severity;
    use std::time::UNIX_EPOCH;

    fn fresh(name: &str) -> std::path::PathBuf {
        // 放在工作區的 target/ 底下
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-logs")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn t(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + s)
    }

    fn lines(dir: &Path, name: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(dir.join("logs").join(name))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn repeats_within_the_window_are_merged() {
        let dir = fresh("merge");
        let mut log = LogFile::open(&dir, "studio", 10, 5).unwrap();
        let d =
            Diagnostic::new(Severity::Warning, "ipc.adapter_log", "line\nbreak").arg("player", "x");
        let other = Diagnostic::new(Severity::Info, "settings.unknown_key", "k").arg("key", "a.b");
        log.write(&d, t(0)).unwrap();
        log.write(&d, t(10)).unwrap();
        log.write(&d, t(59)).unwrap();
        log.write(&d, t(61)).unwrap(); // 窗外：另起一則
        log.write(&other, t(62)).unwrap();
        log.flush(t(63)).unwrap();
        let l = lines(&dir, "studio.log");
        let codes: Vec<String> = l
            .iter()
            .map(|x| x["code"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            codes,
            [
                "ipc.adapter_log",
                "ipc.adapter_log",
                "ipc.adapter_log",
                "settings.unknown_key"
            ]
        );
        assert_eq!(l[0]["message"], "line break");
        assert_eq!(l[0]["args"]["player"], "x");
        assert_eq!(l[1]["repeated"], 2);
        assert!(l[2].get("repeated").is_none());
    }

    #[test]
    fn large_logs_rotate_and_keep_the_set_number_of_files() {
        let dir = fresh("rotate");
        let sb = Sandbox::open(&dir, &Policy::default()).unwrap();
        let chunk = vec![b'x'; 600];
        for _ in 0..10 {
            sb.append_log("lyrics.log", &chunk, 1000, 3).unwrap();
        }
        let mut names: Vec<String> = std::fs::read_dir(dir.join("logs"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["lyrics.1.log", "lyrics.2.log", "lyrics.log"]);
        for n in &names {
            assert!(std::fs::metadata(dir.join("logs").join(n)).unwrap().len() <= 1000);
        }
        // 名稱限制
        assert!(sb.append_log("../x.log", b"x", 1000, 3).is_err());
        assert!(sb.append_log("x.txt", b"x", 1000, 3).is_err());
        assert!(sb.append_log("a.b.log", b"x", 1000, 3).is_err());
    }
}
