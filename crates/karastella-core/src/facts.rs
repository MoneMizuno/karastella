//! 從一個檔算出來的東西（歌詞同步到什麼程度、曲目標籤…）記著，檔案沒變就不重算（docs/spec/folder-scan.md §5）。
//!
//! 先核對再用：檔案的大小、修改時刻（Unix 再加變動時刻）和算的時候都一樣才沿用。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::sandbox::{ConfigDir, IoError};

/// 記在設定資料夾的哪個檔（隨時可以刪；看不懂、或程式換了版本就當沒有）。
pub const STORE: &str = "cache/songs.txt";
const STORE_MAX: u64 = 64 << 20;
/// 算的時候，檔案上一次修改要在這麼久以前才記（同 [`crate::scan`]）。
const SETTLE: Duration = Duration::from_secs(3);

/// 檔案變過沒有的憑據。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    size: u64,
    /// 修改時刻與變動時刻（1970 年起的奈秒；沒有變動時刻的系統是 0）
    modified: i64,
    changed: i64,
}

fn ns(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_nanos()).map_or(i64::MIN, |n| -n),
    }
}

fn mark(p: &Path) -> Option<Mark> {
    let m = std::fs::metadata(p)
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        m.ctime()
            .checked_mul(1_000_000_000)?
            .checked_add(m.ctime_nsec())?
    };
    #[cfg(not(unix))]
    let changed = 0;
    Some(Mark {
        size: m.len(),
        modified: ns(m.modified().ok()?),
        changed,
    })
}

#[derive(Clone, Debug)]
struct Fact {
    mark: Mark,
    value: String,
}

/// 記得的東西；鍵是（種類, 檔案）。整個行程共用一份（[`shared`]）。
#[derive(Debug, Default)]
pub struct Facts {
    all: Mutex<HashMap<String, HashMap<PathBuf, Fact>>>,
    changed: AtomicBool,
}

/// 整個行程共用的那一份。
pub fn shared() -> &'static Facts {
    static SHARED: LazyLock<Facts> = LazyLock::new(Facts::default);
    &SHARED
}

impl Facts {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, HashMap<PathBuf, Fact>>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `file` 的 `kind`：檔案沒變就用記得的，否則用 `work` 算、記下來。算的時候不占著鎖（可以好幾條執行緒一起算）。
    /// `kind` 的結尾是算法的編號，算法改了就加一。
    pub fn get_or(&self, kind: &str, file: &Path, work: impl FnOnce() -> String) -> String {
        crate::scan::wait_loaded();
        let Some(mark) = mark(file) else {
            return work();
        };
        if let Some(f) = self.lock().get(kind).and_then(|m| m.get(file))
            && f.mark == mark
        {
            return f.value.clone();
        }
        let value = work();
        let last = mark.modified.max(mark.changed);
        let settle = i64::try_from(SETTLE.as_nanos()).unwrap_or(i64::MAX);
        if ns(SystemTime::now()).saturating_sub(last) >= settle {
            let fact = Fact {
                mark,
                value: value.clone(),
            };
            self.lock()
                .entry(kind.to_string())
                .or_default()
                .insert(file.to_path_buf(), fact);
            if !self.changed.swap(true, Ordering::Relaxed) {
                crate::scan::wake_saver();
            }
        }
        value
    }

    /// 讀上次記的（`version`：程式的版本，不同就不用——算法可能改了）。
    pub fn load(&self, dir: &ConfigDir, version: &str) {
        let Ok(bytes) = dir.read(STORE, STORE_MAX) else {
            return;
        };
        let Some(got) = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|t| parse(t, version))
        else {
            return;
        };
        let mut all = self.lock();
        for (kind, file, fact) in got {
            all.entry(kind).or_default().entry(file).or_insert(fact);
        }
    }

    /// 寫回設定資料夾（沒變就不寫）。放不下時不寫後面的。
    pub fn save(&self, dir: &ConfigDir, version: &str) -> Result<(), IoError> {
        if !self.changed.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        self.load(dir, version);
        let text = render(
            &self.lock(),
            version,
            usize::try_from(STORE_MAX).unwrap_or(usize::MAX),
        );
        dir.write_atomic(STORE, text.as_bytes())
    }
}

/// 一行一筆，欄位用 Tab 隔開：大小、修改時刻、變動時刻、種類、檔案、值（後兩個寫成 JSON 字串，裡面不會有 Tab 與換行）；
/// 第一行是程式的版本，最後一行是筆數（少了＝沒寫完，整份不要）。
fn render(all: &HashMap<String, HashMap<PathBuf, Fact>>, version: &str, max: usize) -> String {
    let mut out = format!("karastella-songs {version}\n");
    let mut n = 0usize;
    'all: for (kind, files) in all {
        for (file, f) in files {
            let Some(file) = file.to_str() else { continue };
            let line = format!(
                "{}\t{}\t{}\t{kind}\t{}\t{}\n",
                f.mark.size,
                f.mark.modified,
                f.mark.changed,
                serde_json::Value::from(file),
                serde_json::Value::from(f.value.as_str()),
            );
            if out.len() + line.len() + 32 > max {
                break 'all;
            }
            out.push_str(&line);
            n += 1;
        }
    }
    out.push_str(&format!("{n}\n"));
    out
}

fn parse(text: &str, version: &str) -> Option<Vec<(String, PathBuf, Fact)>> {
    let (head, body) = text.strip_suffix('\n')?.split_once('\n')?;
    if head.strip_prefix("karastella-songs ")? != version {
        return None;
    }
    let (body, count) = body.rsplit_once('\n').unwrap_or(("", body));
    let lines: Vec<&str> = body.split('\n').filter(|l| !l.is_empty()).collect();
    if count.parse() != Ok(lines.len()) {
        return None;
    }
    lines
        .into_iter()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let [size, modified, changed, kind, file, value] = f[..] else {
                return None;
            };
            Some((
                kind.to_string(),
                PathBuf::from(serde_json::from_str::<String>(file).ok()?),
                Fact {
                    mark: Mark {
                        size: size.parse().ok()?,
                        modified: modified.parse().ok()?,
                        changed: changed.parse().ok()?,
                    },
                    value: serde_json::from_str(value).ok()?,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_round_trips_and_rejects_other_versions() {
        let mut all: HashMap<String, HashMap<PathBuf, Fact>> = HashMap::new();
        for (kind, file, value) in [
            ("sync", "C:/歌\t曲.lrc", "w"),
            ("tags", "C:/b.flac", "{\"title\":\"一\\n二\"}"),
        ] {
            let mark = Mark {
                size: 3,
                modified: -5,
                changed: 9,
            };
            all.entry(kind.into()).or_default().insert(
                file.into(),
                Fact {
                    mark,
                    value: value.into(),
                },
            );
        }
        let text = render(&all, "1.2.3", 1 << 20);
        let got = parse(&text, "1.2.3").expect("讀得回來");
        assert_eq!(got.len(), 2);
        for (kind, file, f) in got {
            let old = &all[&kind][&file];
            assert_eq!((old.mark, &old.value), (f.mark, &f.value));
        }
        assert!(parse(&text, "1.2.4").is_none());
        for cut in 1..text.len() {
            if text.is_char_boundary(cut) {
                assert!(parse(&text[..cut], "1.2.3").is_none(), "{cut}");
            }
        }
        // 空的也寫得回來
        assert_eq!(
            parse(&render(&HashMap::new(), "1", 99), "1").map(|v| v.len()),
            Some(0)
        );
    }
}
