//! 設定檔的讀寫（`docs/spec/settings.md` §5、§6）：經沙箱的設定資料夾寫入能力（[`ConfigDir`]）。
//!
//! 寫入：加鎖 → 重讀 → 只合併這次改動的鍵 → 暫存檔加改名。壞檔、較新版本存的檔不寫；
//! 設定檔是連結時不寫。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::edit::{Change, apply_changes};
use super::{FILE_NAME, FileState, Loaded, MAX_BYTES, Source, Validator, Value, parse_global};
use crate::diag::{Diagnostic, Severity};
use crate::sandbox::{ConfigDir, IoError, ReadFailure};

/// 鎖檔名（§2）。
pub const LOCK_NAME: &str = "karastella.toml.lock";
/// 拿鎖最多等多久（§6）。
pub const LOCK_WAIT: Duration = Duration::from_secs(2);

/// 存不了的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// 設定資料夾不能寫、鎖拿不到、磁碟滿、設定檔是連結（`settings.not_writable`）。
    NotWritable(IoError),
    /// 設定檔損壞：先「改用預設值並把壞檔改名保留」（[`reset_corrupt`]）。
    Corrupt,
    /// 較新版本的程式存的：不寫回。
    Newer,
    /// 改動的鍵或值不合（程式的錯；畫面不會送出這種改動）。
    Invalid(String),
}

impl SaveError {
    /// 給畫面與記錄用的診斷（`settings.not_writable` 等）。
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            SaveError::NotWritable(e) => Diagnostic::new(
                Severity::Warning,
                "settings.not_writable",
                format!("settings were not saved: {e}"),
            ),
            SaveError::Corrupt => Diagnostic::new(
                Severity::Error,
                "settings.corrupt",
                "the settings file is damaged; it is not overwritten",
            ),
            SaveError::Newer => Diagnostic::new(
                Severity::Warning,
                "settings.newer_version",
                "the settings file was saved by a newer version; it is not written back",
            ),
            SaveError::Invalid(key) => Diagnostic::new(
                Severity::Warning,
                "settings.invalid_value",
                format!("the value of `{key}` is not valid"),
            )
            .arg("key", key.as_str()),
        }
    }
}

/// 讀設定檔（沒有檔＝全部用預設）。
pub fn load(dir: &ConfigDir) -> Loaded {
    match dir.read(FILE_NAME, MAX_BYTES) {
        Ok(bytes) => parse_global(&bytes),
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => parse_global(b""),
        Err(ReadFailure::TooLarge { .. }) => super::corrupt(None, "larger than 1 MB"),
        Err(ReadFailure::Io(e)) => {
            let mut l = parse_global(b"");
            l.state = FileState::Corrupt;
            l.diagnostics.push(Diagnostic::new(
                Severity::Error,
                "settings.corrupt",
                format!("the settings file could not be read ({e}); built-in defaults are used"),
            ));
            l
        }
    }
}

/// 一項改動合不合鍵一覽（§8）：照讀檔時同一套驗證。
fn check_change(c: &Change) -> Result<(), SaveError> {
    let bad = || SaveError::Invalid(c.path.join("."));
    let Some(v) = &c.value else {
        return if c.path.is_empty() {
            Err(bad())
        } else {
            Ok(())
        };
    };
    let Some((first, rest)) = c.path.split_first() else {
        return Err(bad());
    };
    if rest.is_empty() {
        return Err(bad());
    }
    let mut tree = v.clone();
    for name in rest.iter().rev() {
        tree = Value::Table([(name.clone(), tree)].into_iter().collect());
    }
    let mut val = Validator::new(Source::Global);
    val.top(first, &tree);
    if val.diags.is_empty() && !val.layer.values.is_empty() {
        Ok(())
    } else {
        Err(bad())
    }
}

/// 一項改動合不合鍵一覽（給還沒寫檔的草稿用；照存檔時同一套驗證）。
#[must_use]
pub fn valid_change(c: &Change) -> bool {
    check_change(c).is_ok()
}

/// 改動之後設定檔會是什麼樣子，**不寫檔**（設定畫面的草稿即時套用用）。
/// 驗證與存檔相同；設定檔壞了、比程式新或讀不了時回錯誤（照存檔同一套）。
pub fn preview(dir: &ConfigDir, changes: &[Change]) -> Result<String, SaveError> {
    for c in changes {
        check_change(c)?;
    }
    let text = current_text(dir)?;
    let new = apply_changes(&text, changes).map_err(|e| SaveError::Invalid(e.key))?;
    if parse_global(new.as_bytes()).state != FileState::Ok {
        return Err(SaveError::Invalid(String::new()));
    }
    Ok(new)
}

/// 目前設定檔的內容（沒有檔＝空字串）；壞了、比程式新回錯誤。
fn current_text(dir: &ConfigDir) -> Result<String, SaveError> {
    match dir.read(FILE_NAME, MAX_BYTES) {
        Ok(bytes) => {
            let loaded = parse_global(&bytes);
            match loaded.state {
                FileState::Corrupt => return Err(SaveError::Corrupt),
                FileState::Newer => return Err(SaveError::Newer),
                FileState::Ok => {}
            }
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            Ok(String::from_utf8_lossy(bytes).into_owned())
        }
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => Ok(String::new()),
        Err(ReadFailure::TooLarge { .. }) => Err(SaveError::Corrupt),
        Err(ReadFailure::Io(e)) => Err(SaveError::NotWritable(e)),
    }
}

/// 存改動（§6）。
pub fn save(dir: &ConfigDir, changes: &[Change]) -> Result<(), SaveError> {
    for c in changes {
        check_change(c)?;
    }
    let _lock = dir
        .lock(LOCK_NAME, LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    if dir.is_link(FILE_NAME).map_err(SaveError::NotWritable)? {
        return Err(SaveError::NotWritable(IoError {
            code: "io.sandbox_denied",
            path: dir.path().join(FILE_NAME),
            detail: "the settings file is a link; edit it at the link target".into(),
        }));
    }
    let text = current_text(dir)?;
    let new = apply_changes(&text, changes).map_err(|e| SaveError::Invalid(e.key))?;
    // 寫出去之前再驗一次：寫出的檔一定讀得回來
    if parse_global(new.as_bytes()).state != FileState::Ok {
        return Err(SaveError::Invalid(String::new()));
    }
    dir.write_atomic(FILE_NAME, new.as_bytes())
        .map_err(SaveError::NotWritable)
}

/// 「改用預設值並把壞檔改名保留」（§5）：壞檔改名成 `karastella.toml.broken-<日期時間>`，再寫新檔。
/// 回傳改名後的檔名。
pub fn reset_corrupt(dir: &ConfigDir, now: SystemTime) -> Result<String, SaveError> {
    let _lock = dir
        .lock(LOCK_NAME, LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let stamp = utc_stamp(now);
    let mut backup = format!("{FILE_NAME}.broken-{stamp}");
    for n in 2..100 {
        match dir.rename_new(FILE_NAME, &backup) {
            Ok(()) => break,
            Err(e) if e.detail == "target already exists" => {
                backup = format!("{FILE_NAME}.broken-{stamp}-{n}");
            }
            Err(e) => return Err(SaveError::NotWritable(e)),
        }
    }
    let fresh = apply_changes("", &[]).map_err(|e| SaveError::Invalid(e.key))?;
    dir.write_atomic(FILE_NAME, fresh.as_bytes())
        .map_err(SaveError::NotWritable)?;
    Ok(backup)
}

/// `YYYYMMDD-HHMMSS`（UTC）。
pub(crate) fn utc_stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Howard Hinnant 的 civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp() {
        assert_eq!(utc_stamp(UNIX_EPOCH), "19700101-000000");
        let t = UNIX_EPOCH + Duration::from_secs(946_684_800 + 3 * 3600 + 4 * 60 + 5);
        assert_eq!(utc_stamp(t), "20000101-030405");
        // 閏年的 2 月 29 日
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(utc_stamp(leap), "20000229-000000");
    }
}
