//! 自動存檔（design/dialogs §3.2）。
//!
//! - 自動存檔是工作目錄 `autosave/<工作階段 id>.kstproj` 的一份獨立的專案檔：同一個工作階段改名取代同一份，
//!   不覆寫專案檔。檔內的 `work.autosave` 記工作階段 id、原來的檔（專案或歌詞檔；從沒存過的沒有）與寫的時間。
//! - 正常存的專案檔不帶 `work.autosave`（復原後存檔時拿掉）。
//! - 嵌入的音訊目前不做（有嵌入音訊的專案存回時拒絕），所以自動存檔裡也不會有。

use std::path::PathBuf;

use serde_json::{Map, Value};

use super::container::{self, Limits};
use crate::formats::read::ReadError;

/// 自動存檔在工作目錄裡的資料夾。
pub const DIR: &str = "autosave";

/// 原來的檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// 從沒存過（新增的，或貼上的文字）
    None,
    /// 專案檔
    Project(PathBuf),
    /// 歌詞檔（開的是歌詞檔、還沒存成專案）
    Lyrics(PathBuf),
}

/// `work.autosave` 的內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutosaveInfo {
    pub session_id: String,
    pub origin: Origin,
    /// 寫的時間（RFC 3339 的 UTC 寫法）
    pub saved_at: String,
}

/// 工作階段 id：32 個小寫十六進位字（檔名就是它，不能帶路徑）。
pub fn valid_session_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 新的工作階段 id（32 個小寫十六進位字＝128 位元的亂數；Qt 版用 `uuid.uuid4.hex`，格式相同）。
/// 系統的亂數來源不能用時（極少見）退回用時間與行程 id 拼，仍是 32 個十六進位字。
pub fn new_session_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mixed = t ^ (u128::from(std::process::id()) << 64);
        b = mixed.to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 自動存檔的檔名（`<id>.kstproj`；改名前的版本留下的 `.ktnproj` 照樣列出、復原）。
pub fn file_name(session_id: &str) -> String {
    format!("{session_id}.{}", super::EXTENSION)
}

impl AutosaveInfo {
    pub fn to_value(&self) -> Value {
        let mut o = Map::new();
        o.insert("session_id".into(), Value::from(self.session_id.clone()));
        let (kind, path) = match &self.origin {
            Origin::None => ("none", None),
            Origin::Project(p) => ("project", Some(p)),
            Origin::Lyrics(p) => ("lyrics", Some(p)),
        };
        o.insert("origin".into(), Value::from(kind));
        if let Some(p) = path {
            o.insert(
                "origin_path".into(),
                Value::from(p.to_string_lossy().into_owned()),
            );
        }
        o.insert("saved_at".into(), Value::from(self.saved_at.clone()));
        Value::Object(o)
    }

    /// 看不懂（缺欄位、id 不對）時 None。
    pub fn from_value(v: &Value) -> Option<AutosaveInfo> {
        let o = v.as_object()?;
        let session_id = o.get("session_id")?.as_str()?.to_string();
        if !valid_session_id(&session_id) {
            return None;
        }
        let path = o
            .get("origin_path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let origin = match (o.get("origin")?.as_str()?, path) {
            ("none", _) => Origin::None,
            ("project", Some(p)) => Origin::Project(p),
            ("lyrics", Some(p)) => Origin::Lyrics(p),
            _ => return None,
        };
        Some(AutosaveInfo {
            session_id,
            origin,
            saved_at: o.get("saved_at")?.as_str()?.to_string(),
        })
    }
}

/// 只看自動存檔的 `work.autosave`（復原清單用；不解歌詞）。不是自動存檔（沒有或看不懂）時 None；
/// 容器壞了回錯誤。
pub fn peek(bytes: &[u8], limits: &Limits) -> Result<Option<AutosaveInfo>, ReadError> {
    let c = container::read(bytes, limits)?;
    let v: Value = match serde_json::from_slice(&c.project_json) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    Ok(v.get("work")
        .and_then(|w| w.get("autosave"))
        .and_then(AutosaveInfo::from_value))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain_hex() {
        assert!(valid_session_id(&"0123456789abcdef".repeat(2)));
        assert!(!valid_session_id(&"0123456789ABCDEF".repeat(2)));
        assert!(!valid_session_id("../x"));
        assert!(!valid_session_id(&"a".repeat(31)));
    }

    #[test]
    fn info_round_trips_and_rejects_broken() {
        for origin in [
            Origin::None,
            Origin::Project(PathBuf::from("song.ktnproj")),
            Origin::Lyrics(PathBuf::from("song.lrc")),
        ] {
            let i = AutosaveInfo {
                session_id: "ab".repeat(16),
                origin,
                saved_at: "2000-01-01T00:00:00Z".into(),
            };
            assert_eq!(AutosaveInfo::from_value(&i.to_value()), Some(i));
        }
        let bad = |v: Value| AutosaveInfo::from_value(&v);
        assert_eq!(bad(serde_json::json!({"session_id": "x"})), None);
        assert_eq!(
            bad(
                serde_json::json!({"session_id": "ab".repeat(16), "origin": "project", "saved_at": "t"})
            ),
            None
        );
        assert_eq!(
            bad(
                serde_json::json!({"session_id": "ab".repeat(16), "origin": "other", "saved_at": "t"})
            ),
            None
        );
    }
}

#[cfg(test)]
mod session_id_tests {
    use super::*;

    #[test]
    fn new_session_ids_are_valid_and_differ() {
        let a = new_session_id();
        let b = new_session_id();
        assert!(valid_session_id(&a) && valid_session_id(&b));
        assert_ne!(a, b);
    }
}
