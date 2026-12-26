//! 這一首的間奏設定（Qt 版 `interlude.py`）：歌詞 ▸ 標註 ▸ 間奏 ▸。
//!
//! - 空白行（主軌上有時間、沒有字的行）標「自動判斷／是間奏／不是間奏」：選取範圍裡的空白行一起標，其他行略過；
//!   選取裡沒有空白行時三項都停用。
//! - 「這首的間奏門檻 ▸」：照設定、3～20 秒（和桌面歌詞右鍵選單的同一組）。
//! - 存在專案檔的 `work.interlude` 與這首記住的設定（`records/lyrics.json`；空白行用時間對回），**不寫進歌詞檔**。
//!   不是編輯步驟：不進復原歷史，算未存變更（PV-110）。改了就重寫紀錄的間奏那兩欄（其他欄照舊）、告訴桌面歌詞重讀。
//! - 歌詞表的演唱者欄看得到標記（PV-111，見 [`crate::studio_table`]）。

use karastella_core::edit::session::Session;
use serde_json::{Map, Value};

/// 標記的三項（None＝自動判斷）。
pub const MARKS: [(&str, Option<bool>); 3] = [
    ("lyric.mark.interlude.auto", None),
    ("lyric.mark.interlude.yes", Some(true)),
    ("lyric.mark.interlude.no", Some(false)),
];

/// 這首的間奏門檻（毫秒；None＝照設定）——和桌面歌詞的「這首的間奏門檻 ▸」同一組。
pub const GAPS: [(&str, Option<i64>); 7] = [
    ("lyric.mark.interludeGap.default", None),
    ("lyric.mark.interludeGap.3", Some(3000)),
    ("lyric.mark.interludeGap.5", Some(5000)),
    ("lyric.mark.interludeGap.8", Some(8000)),
    ("lyric.mark.interludeGap.10", Some(10000)),
    ("lyric.mark.interludeGap.15", Some(15000)),
    ("lyric.mark.interludeGap.20", Some(20000)),
];

/// 紀錄裡「有要記的」那幾欄（Qt 版 `record_has_content`）。
const CONTENT_KEYS: [&str; 8] = [
    "no_split",
    "reverted",
    "roles",
    "auto_reading",
    "interlude",
    "interlude_gap_ms",
    "singer_colors",
    "singer_order",
];

/// 跟著目前文件的欄位（間奏、「管理演唱者」設的顏色與順序）；其他欄位由辨識結果那一邊寫。
const LIVE_KEYS: [&str; 4] = [
    "interlude",
    "interlude_gap_ms",
    "singer_colors",
    "singer_order",
];

/// 演唱者的顏色與順序跟著這首記住的設定（singer-display §3.4）：記著上次看到的樣子。
#[derive(Default)]
pub struct Colors {
    key: Option<Map<String, Value>>,
    seen: (std::collections::BTreeMap<String, String>, Vec<String>),
}

impl Colors {
    /// 文件改了（含復原、重做）之後看一次；回要不要改寫紀錄。換了一份文件時只記下現在的樣子。
    pub fn moved(&mut self, s: &Session) -> bool {
        let key = s.song_record_key();
        let now = (s.singer_colors_to_record(), s.singer_order_to_record());
        let moved = key.is_some() && key == self.key && now != self.seen;
        self.key = key;
        self.seen = now;
        moved
    }
}

/// 一個指令要做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Mark(Option<bool>),
    Gap(Option<i64>),
}

#[must_use]
pub fn action_of(id: &str) -> Option<Action> {
    MARKS
        .iter()
        .find(|(x, _)| *x == id)
        .map(|(_, v)| Action::Mark(*v))
        .or_else(|| {
            GAPS.iter()
                .find(|(x, _)| *x == id)
                .map(|(_, ms)| Action::Gap(*ms))
        })
}

fn t(src: &str) -> String {
    crate::tc("Interlude", "", src)
}

/// 選取裡沒有空白行時的說明。
#[must_use]
pub fn no_blank_text() -> String {
    t("選取裡沒有空白行：間奏只標在有時間、沒有字的行。")
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// 舊的紀錄換掉跟著文件的那幾欄（照 `current`），其他欄照舊；沒有要記的時 None（拿掉那一筆）。
#[must_use]
pub fn merged(
    mut old: Map<String, Value>,
    current: &Map<String, Value>,
) -> Option<Map<String, Value>> {
    follow(&mut old, current);
    has_content(&old).then_some(old)
}

/// 跟著文件的那幾欄照目前的（沒有就拿掉）。
pub fn follow(record: &mut Map<String, Value>, current: &Map<String, Value>) {
    for k in LIVE_KEYS {
        match current.get(k) {
            Some(v) if truthy(v) => {
                record.insert(k.into(), v.clone());
            }
            _ => {
                record.remove(k);
            }
        }
    }
}

/// 有沒有要記的（沒有就拿掉那一筆）。
#[must_use]
pub fn has_content(record: &Map<String, Value>) -> bool {
    CONTENT_KEYS
        .iter()
        .any(|k| record.get(*k).is_some_and(truthy))
}

/// 照目前的間奏設定改寫這首記住的設定（Qt 版 `Interlude.remember`）。新文件（沒有紀錄的鍵）時什麼都不做、回 `Ok(false)`；
/// 寫了回 `Ok(true)`（之後要告訴桌面歌詞重讀）；寫不進去時回要寫在狀態列的那一句。
pub fn remember(dir: &karastella_core::sandbox::ConfigDir, s: &Session) -> Result<bool, String> {
    use karastella_core::settings::files::{RecordKind, load_records, put_record, remove_record};
    let Some(key) = s.song_record_key() else {
        return Ok(false);
    };
    let old = load_records(dir, RecordKind::Lyrics)
        .get(&key)
        .map(|e| e.value.clone())
        .unwrap_or_default();
    let now = std::time::SystemTime::now();
    let done = match merged(old, &s.song_record().to_value()) {
        Some(value) => put_record(dir, RecordKind::Lyrics, key, value, now),
        None => remove_record(dir, RecordKind::Lyrics, &key, now),
    };
    done.map(|()| true)
        .map_err(|e| t("這首記住的設定未能儲存（{0}）。").replace("{0}", &e.diagnostic().code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_map_to_actions_like_qt() {
        assert_eq!(
            action_of("lyric.mark.interlude.yes"),
            Some(Action::Mark(Some(true)))
        );
        assert_eq!(
            action_of("lyric.mark.interlude.auto"),
            Some(Action::Mark(None))
        );
        assert_eq!(
            action_of("lyric.mark.interludeGap.15"),
            Some(Action::Gap(Some(15000)))
        );
        assert_eq!(
            action_of("lyric.mark.interludeGap.default"),
            Some(Action::Gap(None))
        );
        assert_eq!(action_of("lyric.mark.other"), None);
        // 選單上的十項都在
        let menus = crate::studio_menus::STUDIO_IDS;
        for id in MARKS.iter().map(|m| m.0).chain(GAPS.iter().map(|g| g.0)) {
            assert!(menus.contains(&id), "{id}");
        }
    }

    #[test]
    fn merged_replaces_only_the_interlude_fields() {
        let old = json!({"no_split": true, "interlude": [{"at": 1000, "interlude": true}], "interlude_gap_ms": 5000});
        let Value::Object(old) = old else {
            unreachable!()
        };
        // 間奏全部拿掉：其他欄留著
        let cur = Map::new();
        let got = merged(old.clone(), &cur).unwrap();
        assert_eq!(Value::Object(got), json!({"no_split": true}));
        // 換成新的
        let Value::Object(cur) = json!({"interlude": [{"at": 2000, "interlude": false}], "interlude_gap_ms": 8000, "no_split": false})
        else {
            unreachable!()
        };
        let got = merged(old, &cur).unwrap();
        assert_eq!(
            Value::Object(got),
            json!({"no_split": true, "interlude": [{"at": 2000, "interlude": false}], "interlude_gap_ms": 8000})
        );
        // 只剩間奏而且拿掉了：整筆拿掉
        let Value::Object(only) = json!({"interlude_gap_ms": 3000}) else {
            unreachable!()
        };
        assert_eq!(merged(only, &Map::new()), None);
    }
}
