//! 專案裡的音檔參照（project-format §2 `audio`）。
//!
//! - `path`：相對於專案檔所在資料夾的路徑（`/` 分隔），**每次寫出時照目的檔的位置重算**；跨磁碟代號
//!   （或其他算不出相對路徑的情況）時不寫。
//! - `absolute`：絕對路徑，當備援（專案檔被搬走、相對路徑對不上時用）。
//! - `sha256`、`duration_ms`：重新定位時確認是不是同一個檔（dialogs §3）。
//! - `embedded`：嵌入在專案檔的 `audio/` 裡。自動存檔不帶音檔、只留這個記號：復原時回原專案檔去拿（dialogs §3.2）。
//! - 看不懂的鍵原樣帶著；認得的鍵型別不對時當作沒有（不會讓整份專案讀不起來）。

use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value};

/// 專案記的音檔。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioRef {
    /// 讀進來時的相對路徑（照原樣；寫出時重算）
    pub path: Option<String>,
    /// 絕對路徑（綁定時記下的那一個）
    pub absolute: Option<PathBuf>,
    pub sha256: Option<String>,
    pub duration_ms: Option<u64>,
    pub embedded: bool,
    unknown: Map<String, Value>,
}

const KNOWN: [&str; 5] = ["path", "absolute", "sha256", "duration_ms", "embedded"];

impl AudioRef {
    /// 新綁定的音檔。
    pub fn bound(absolute: PathBuf, sha256: String, duration_ms: u64) -> AudioRef {
        AudioRef {
            path: None,
            absolute: Some(absolute),
            sha256: Some(sha256),
            duration_ms: Some(duration_ms),
            embedded: false,
            unknown: Map::new(),
        }
    }

    /// 專案檔裡的 `audio`。不是物件時回 None（呼叫端照原樣帶著）。
    pub fn from_value(v: &Value) -> Option<AudioRef> {
        let o = v.as_object()?;
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        Some(AudioRef {
            path: text("path").filter(|p| !p.is_empty()),
            absolute: text("absolute")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            sha256: text("sha256").filter(|h| is_sha256(h)),
            duration_ms: o.get("duration_ms").and_then(Value::as_u64),
            embedded: o.get("embedded").and_then(Value::as_bool).unwrap_or(false),
            unknown: o
                .iter()
                .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        })
    }

    /// 要找的位置（照順序試）：相對於 `project_file` 所在資料夾的 `path`，再來是 `absolute`。
    pub fn candidates(&self, project_file: Option<&Path>) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let (Some(rel), Some(dir)) = (&self.path, project_file.and_then(Path::parent)) {
            let p = Path::new(rel);
            if p.is_relative() {
                out.push(normalize(&dir.join(p)));
            }
        }
        if let Some(abs) = &self.absolute
            && abs.is_absolute()
            && !out.contains(abs)
        {
            out.push(abs.clone());
        }
        out
    }

    /// 寫進 `dest`（專案檔要存的位置；None＝還不知道）時的 `audio`。
    pub fn to_value(&self, dest: Option<&Path>) -> Value {
        let mut o = self.unknown.clone();
        let rel = match (&self.absolute, dest.and_then(Path::parent)) {
            (Some(abs), Some(dir)) => relative(abs, dir),
            // 沒有絕對路徑（舊的專案只記相對路徑）時照原樣
            (None, _) => self.path.clone(),
            _ => None,
        };
        if let Some(rel) = rel {
            o.insert("path".into(), Value::String(rel));
        }
        if let Some(abs) = &self.absolute {
            o.insert(
                "absolute".into(),
                Value::String(abs.to_string_lossy().into_owned()),
            );
        }
        if let Some(h) = &self.sha256 {
            o.insert("sha256".into(), Value::String(h.clone()));
        }
        if let Some(d) = self.duration_ms {
            o.insert("duration_ms".into(), Value::from(d));
        }
        o.insert("embedded".into(), Value::Bool(self.embedded));
        Value::Object(o)
    }

    /// 顯示用的檔名（路徑的最後一段）。
    pub fn file_name(&self) -> Option<String> {
        let from = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        self.absolute
            .as_deref()
            .and_then(from)
            .or_else(|| self.path.as_deref().map(Path::new).and_then(from))
    }
}

/// 音檔的 SHA-256（小寫十六進位）。每 1 MiB 回報一次進度（0～1），`progress` 回 false 就停（回 None）。
pub fn sha256_hex(bytes: &[u8], progress: &mut dyn FnMut(f64) -> bool) -> Option<String> {
    use sha2::{Digest, Sha256};
    const CHUNK: usize = 1 << 20;
    let mut h = Sha256::new();
    let total = bytes.len().max(1) as f64;
    for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
        h.update(chunk);
        if !progress(((i + 1) * CHUNK).min(bytes.len()) as f64 / total) {
            return None;
        }
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 要嵌入的音檔讀進來：照 `places` 的順序，第一個讀得到、而且就是綁定的那一個（`want`＝綁定時記的雜湊；沒記過就收）。
/// 回（檔名, 內容, 雜湊）；都不是時 None。大的音檔要好幾秒：在背景執行緒呼叫，再交給 `Session::embed_known`。
pub fn read_to_embed(
    places: &[std::path::PathBuf],
    want: Option<&str>,
    max_bytes: u64,
) -> Option<(String, std::sync::Arc<Vec<u8>>, String)> {
    places.iter().find_map(|p| {
        let bytes = crate::sandbox::read_any(p, max_bytes).ok()?;
        let sha = sha256_hex(&bytes, &mut |_| true)?;
        let name = p.file_name()?.to_string_lossy().into_owned();
        want.is_none_or(|w| w == sha)
            .then(|| (name, std::sync::Arc::new(bytes), sha))
    })
}

fn is_sha256(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 去掉 `.` 與 `..`（只做字面上的，不碰檔案系統）。
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `target` 相對於資料夾 `base` 的路徑（`/` 分隔）。兩者不在同一個根（磁碟代號、UNC 分享）時 None。
/// Windows 的路徑不分大小寫：根與資料夾名稱照不分大小寫比。
pub fn relative(target: &Path, base: &Path) -> Option<String> {
    let (target, base) = (normalize(target), normalize(base));
    let t: Vec<Component> = target.components().collect();
    let b: Vec<Component> = base.components().collect();
    let same = |x: &Component, y: &Component| {
        let (x, y) = (
            x.as_os_str().to_string_lossy(),
            y.as_os_str().to_string_lossy(),
        );
        if cfg!(windows) {
            x.to_lowercase() == y.to_lowercase()
        } else {
            x == y
        }
    };
    let root = |v: &[Component]| {
        v.iter()
            .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
            .count()
    };
    let (rt, rb) = (root(&t), root(&b));
    if rt == 0 || rt != rb || !t[..rt].iter().zip(&b[..rb]).all(|(x, y)| same(x, y)) {
        return None;
    }
    let common = t.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
    let mut parts: Vec<String> = Vec::new();
    for _ in common..b.len() {
        parts.push("..".into());
    }
    for c in &t[common..] {
        parts.push(c.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(windows)]
    #[test]
    fn relative_paths_on_windows() {
        let r = |t: &str, b: &str| relative(Path::new(t), Path::new(b));
        assert_eq!(
            r(r"D:\music\a.flac", r"D:\work\proj").as_deref(),
            Some("../../music/a.flac")
        );
        assert_eq!(
            r(r"D:\work\proj\a.flac", r"D:\work\proj").as_deref(),
            Some("a.flac")
        );
        assert_eq!(
            r(r"d:\Work\x\a.flac", r"D:\work").as_deref(),
            Some("x/a.flac")
        );
        // 跨磁碟代號：只存絕對路徑
        assert_eq!(r(r"E:\music\a.flac", r"D:\work"), None);
        assert_eq!(r(r"\\nas\share\a.flac", r"D:\work"), None);
        assert_eq!(r("a.flac", r"D:\work"), None);
    }

    #[cfg(windows)]
    #[test]
    fn written_path_follows_the_destination() {
        let a = AudioRef::bound(PathBuf::from(r"D:\music\song.flac"), "a".repeat(64), 1234);
        let v = a.to_value(Some(Path::new(r"D:\work\p.ktnproj")));
        assert_eq!(v["path"], "../music/song.flac");
        assert_eq!(v["absolute"], r"D:\music\song.flac");
        assert_eq!(v["duration_ms"], 1234);
        assert_eq!(v["embedded"], false);
        // 自動存檔在更深一層：相對路徑也跟著算對
        let v = a.to_value(Some(Path::new(r"D:\work\autosave\x.ktnproj")));
        assert_eq!(v["path"], "../../music/song.flac");
        let v = a.to_value(Some(Path::new(r"E:\elsewhere\p.ktnproj")));
        assert!(v.get("path").is_none());
        // 讀回來：先找相對路徑，再找絕對路徑
        let back =
            AudioRef::from_value(&a.to_value(Some(Path::new(r"D:\work\p.ktnproj")))).unwrap();
        assert_eq!(
            back.candidates(Some(Path::new(r"D:\moved\p.ktnproj"))),
            vec![PathBuf::from(r"D:\music\song.flac")]
        );
        assert_eq!(
            back.candidates(Some(Path::new(r"D:\a\b\p.ktnproj"))),
            vec![
                PathBuf::from(r"D:\a\music\song.flac"),
                PathBuf::from(r"D:\music\song.flac")
            ]
        );
    }

    #[test]
    fn sha256_matches_the_known_value_and_can_stop() {
        assert_eq!(
            sha256_hex(b"abc", &mut |_| true).as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        let big = vec![0u8; 3 << 20];
        let mut n = 0;
        assert!(
            sha256_hex(&big, &mut |_| {
                n += 1;
                n < 2
            })
            .is_none()
        );
    }

    #[test]
    fn unknown_keys_are_kept_and_bad_types_ignored() {
        let v = json!({"path": 5, "sha256": "zz", "embedded": "x", "future": {"k": 1}});
        let a = AudioRef::from_value(&v).unwrap();
        assert_eq!(
            (a.path.clone(), a.sha256.clone(), a.embedded),
            (None, None, false)
        );
        let out = a.to_value(None);
        assert_eq!(out["future"], json!({"k": 1}));
        assert!(AudioRef::from_value(&json!("text")).is_none());
        // 只有相對路徑的舊專案：照原樣寫回
        let old = AudioRef::from_value(&json!({"path": "../song.flac"})).unwrap();
        assert_eq!(
            old.to_value(Some(Path::new("/x/p.ktnproj")))["path"],
            "../song.flac"
        );
        assert_eq!(old.file_name().as_deref(), Some("song.flac"));
    }
}
