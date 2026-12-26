//! 這首記住的設定（settings §9.1 `records/lyrics.json`；design/dialogs §9.3；authoring-conventions §6.12 A-3、§6.15 A-6）。
//!
//! - 鍵：{`sha256`, `format`, `encoding`}——交給 reader 的位元組的 SHA-256、採用的格式、採用的編碼（小寫的 WHATWG 標籤）。
//!   和 `Session::source_key` 是同一個算法；沒有編碼（外掛格式沒回報）時沒有鍵，不記。
//! - 值：{`no_split`：這首不自動分軌, `reverted`：還原了哪幾項——每一項是（讀入時那一行自己的文字, 辨識給它的去處,
//!   同樣的（文字, 去處）在讀入行序裡的出現序號）}。
//! - 去處的寫法：`<種類>.<名稱>`，種類是 `layers`（效果疊層）、`info`（資訊行與資訊區塊、結尾標記）、`split`（自動分軌）、
//!   `prefix`（演唱者前綴）；某一種辨識這次沒跑時，那一種的項目不對回、也不算對不回。
//! - `interlude_gap_ms`、`interlude`：這一首的間奏門檻與空白行的標記（空白行的時間 → 是不是間奏）。
//!   沒有時不寫（舊的紀錄照舊讀得懂）。
//! - `roles`：指定每組的角色（PV-167）——每組第 1、2、3…行是什麼（`main`、`kana`、`translation`、
//!   `romanization`、`simultaneous`）。開檔時照它整首重新分軌；沒有時不寫（舊的紀錄照舊）。
//! - `auto_reading`：讀音自動推測（design/auto-reading §2.4）——`{"ask": false}`＝這首選了「這首不用」，提示列不再問。
//!   沒有時不寫。
//! - `singer_colors`：「管理演唱者」設的顏色（名字 → `#rrggbb`；singer-display §3.4）——歌詞檔沒有地方寫顏色。
//!   和歌詞檔自己寫的一樣時不記；沒有時不寫。
//! - `singer_order`：在「管理演唱者」改過的順序（名字）：第一位與自動的顏色照它，不照唱的句數（singer-display V-3）。
//!   沒改過時不寫。
//! - CLI 一律不看（只有 Studio 與之後的桌面歌詞經設定資料夾讀）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::ir::Document;

/// 一首歌記住的設定。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SongRecord {
    /// 這首不自動分軌
    #[serde(default)]
    pub no_split: bool,
    /// 還原了哪幾項
    #[serde(default)]
    pub reverted: Vec<RevertedEntry>,
    /// 這一首另外設的間奏門檻（毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interlude_gap_ms: Option<i64>,
    /// 空白行的「是／不是間奏」
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interlude: Vec<InterludeMark>,
    /// 指定每組的角色（每組第幾行是什麼；PV-167）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<GroupRole>,
    /// 讀音自動推測（design/auto-reading §2.4）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_reading: Option<AutoReadingRecord>,
    /// 「管理演唱者」設的顏色（名字 → `#rrggbb`；singer-display §3.4）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub singer_colors: BTreeMap<String, String>,
    /// 「管理演唱者」改過的順序（名字；singer-display V-3）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub singer_order: Vec<String>,
}

/// 這首的讀音自動推測：`ask = false`＝「這首不用」（提示列不再問）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoReadingRecord {
    #[serde(default = "yes")]
    pub ask: bool,
}

fn yes() -> bool {
    true
}

/// 指定每組的角色裡一個位置的角色（PV-167）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupRole {
    /// 原文（留在主軌）
    Main,
    /// 假名行（掛在同一組的主行）
    Kana,
    Translation,
    Romanization,
    Simultaneous,
}

impl GroupRole {
    /// 紀錄與綁定用的寫法。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            GroupRole::Main => "main",
            GroupRole::Kana => "kana",
            GroupRole::Translation => "translation",
            GroupRole::Romanization => "romanization",
            GroupRole::Simultaneous => "simultaneous",
        }
    }

    /// 從寫法讀；看不懂時 None。
    #[must_use]
    pub fn parse(s: &str) -> Option<GroupRole> {
        Some(match s {
            "main" => GroupRole::Main,
            "kana" => GroupRole::Kana,
            "translation" => GroupRole::Translation,
            "romanization" => GroupRole::Romanization,
            "simultaneous" => GroupRole::Simultaneous,
            _ => return None,
        })
    }
}

/// 一個空白行的標記：那一行的時間（行頭；沒有時第一個單位的開始）與是不是間奏。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterludeMark {
    pub at: i64,
    pub interlude: bool,
}

/// 還原了的一項。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RevertedEntry {
    /// 讀入時那一行自己的文字（cue 內的一行是它自己那一段）
    pub text: String,
    /// 辨識給它的去處（`split.track:translation:1`、`split.reading`、`info.line`…）
    pub dest: String,
    /// 同樣的（文字, 去處）在讀入行序裡是第幾個（從 0 起）
    pub ordinal: u32,
}

impl RevertedEntry {
    /// 去處的種類：`layers`、`info`、`split`、`prefix`。
    #[must_use]
    pub fn family(&self) -> &str {
        family_of(&self.dest)
    }
}

/// 去處的種類（`.` 前面那一段）。
#[must_use]
pub fn family_of(dest: &str) -> &str {
    dest.split(['.', ':']).next().unwrap_or("")
}

impl SongRecord {
    /// 從紀錄的值讀（看不懂的欄位略過；整份看不懂回 None）。
    #[must_use]
    pub fn from_value(v: &Map<String, Value>) -> Option<SongRecord> {
        serde_json::from_value(Value::Object(v.clone())).ok()
    }

    /// 寫進紀錄的值。
    #[must_use]
    pub fn to_value(&self) -> Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }

    /// 沒有要記的（不自動分軌沒勾、也沒有還原的項目）：紀錄拿掉。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.no_split
            && self.reverted.is_empty()
            && self.interlude_gap_ms.is_none()
            && self.interlude.is_empty()
            && self.roles.is_empty()
            && self.auto_reading.is_none_or(|a| a.ask)
            && self.singer_colors.is_empty()
            && self.singer_order.is_empty()
    }
}

/// 紀錄的鍵（JSON 物件）。
#[must_use]
pub fn record_key(sha256: &str, format: &str, encoding: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("sha256".into(), Value::String(sha256.to_string()));
    m.insert("format".into(), Value::String(format.to_string()));
    m.insert(
        "encoding".into(),
        Value::String(encoding.to_ascii_lowercase()),
    );
    m
}

/// 讀進來的文件的鍵：交給 reader 的位元組、reader 記下的格式與編碼（`SourceInfo`）。沒有編碼時 None。
#[must_use]
pub fn key_of(bytes: &[u8], doc: &Document) -> Option<Map<String, Value>> {
    let src = doc.source.as_ref()?;
    let sha = match &src.sha256 {
        Some(h) => h.clone(),
        None => hex(&Sha256::digest(bytes)),
    };
    Some(record_key(&sha, &src.format, src.encoding.as_deref()?))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 這次跑了哪幾種辨識（沒跑的那一種，紀錄裡的項目不對回）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    pub layers: bool,
    pub info: bool,
    pub split: bool,
    pub prefix: bool,
}

impl Ran {
    #[must_use]
    pub fn of(opts: &crate::recognize::Options) -> Ran {
        Ran {
            layers: opts.layers,
            info: opts.info,
            split: opts.split,
            prefix: opts.prefix,
        }
    }

    #[must_use]
    pub fn has(&self, family: &str) -> bool {
        match family {
            "layers" => self.layers,
            "info" => self.info,
            "split" => self.split,
            "prefix" => self.prefix,
            _ => false,
        }
    }
}

/// 查紀錄的函式（鍵 → 值）；Studio 經設定資料夾讀，CLI 不給。
pub type Lookup<'a> = &'a dyn Fn(&Map<String, Value>) -> Option<SongRecord>;

/// 辨識結果一項的種類（紀錄的去處的種類）：`layers`、`info`、`split`、`prefix`。
#[must_use]
pub fn family_of_item(item: &crate::recognize::Item) -> &'static str {
    use crate::recognize::Item;
    match item {
        Item::LayerCopy { .. } => "layers",
        Item::InfoLine { .. }
        | Item::TitleDisplay { .. }
        | Item::CreditAdded { .. }
        | Item::EndMark { .. } => "info",
        Item::Prefix { .. }
        | Item::Continued { .. }
        | Item::SingerAdded { .. }
        | Item::SingerReading { .. } => "prefix",
        _ => "split",
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_and_unknown_fields_are_ignored() {
        let r = SongRecord {
            no_split: true,
            reverted: vec![RevertedEntry {
                text: "a".into(),
                dest: "split.reading".into(),
                ordinal: 2,
            }],
            ..SongRecord::default()
        };
        let mut v = r.to_value();
        // 間奏、角色的欄位沒有時不寫（舊的紀錄長得一樣）
        assert!(!v.contains_key("interlude") && !v.contains_key("interlude_gap_ms"));
        assert!(!v.contains_key("roles"));
        assert_eq!(SongRecord::from_value(&v).unwrap(), r);
        v.insert("later".into(), Value::Bool(true));
        assert_eq!(SongRecord::from_value(&v).unwrap(), r);
        assert!(SongRecord::default().is_empty());
        let it = SongRecord {
            interlude_gap_ms: Some(8000),
            interlude: vec![InterludeMark {
                at: 2000,
                interlude: false,
            }],
            ..SongRecord::default()
        };
        assert!(!it.is_empty());
        assert_eq!(SongRecord::from_value(&it.to_value()).unwrap(), it);
        // 指定的角色：寫成小寫的字串；只有角色也算有要記的
        let roles = SongRecord {
            roles: vec![GroupRole::Main, GroupRole::Kana, GroupRole::Translation],
            ..SongRecord::default()
        };
        assert!(!roles.is_empty());
        let v = roles.to_value();
        assert_eq!(
            v.get("roles").unwrap(),
            &serde_json::json!(["main", "kana", "translation"])
        );
        assert_eq!(SongRecord::from_value(&v).unwrap(), roles);
        assert_eq!(
            GroupRole::parse("simultaneous"),
            Some(GroupRole::Simultaneous)
        );
        assert_eq!(GroupRole::parse("x"), None);
        assert_eq!(family_of("split.track:translation:1"), "split");
        assert_eq!(family_of("prefix"), "prefix");
        let k = record_key("ab", "lrc-a2", "UTF-8");
        assert_eq!(k.get("encoding").unwrap(), "utf-8");
    }

    #[test]
    fn auto_reading_ask_is_kept() {
        // 沒有時不寫；「這首不用」寫成 {"ask": false}、算有內容
        assert!(
            !SongRecord::default()
                .to_value()
                .contains_key("auto_reading")
        );
        let r = SongRecord {
            auto_reading: Some(AutoReadingRecord { ask: false }),
            ..SongRecord::default()
        };
        let v = r.to_value();
        assert_eq!(
            v.get("auto_reading").unwrap(),
            &serde_json::json!({ "ask": false })
        );
        assert_eq!(SongRecord::from_value(&v).unwrap(), r);
        assert!(!r.is_empty());
        // 寫成 ask = true（或少了 ask）等於沒記
        let mut v = Map::new();
        v.insert("auto_reading".into(), serde_json::json!({}));
        let back = SongRecord::from_value(&v).unwrap();
        assert_eq!(back.auto_reading, Some(AutoReadingRecord { ask: true }));
        assert!(back.is_empty());
    }
}
