//! 專案覆寫的設定（選項的「只用在本專案」；design/dialogs §9.2「範圍」、settings §4）。
//!
//! 存在專案檔的 `settings`（照 TOML 的表格巢狀）。設成「只用在本專案」或改回跟隨全域都算一步可復原的專案編輯、
//! 標為未存變更。只收 settings §8 的「專案」欄打 ✓ 的鍵，值照同一份驗證；專案檔裡原本就有、不能覆寫或認不得的鍵
//! 照原樣保留（`parse_project` 不採用它，settings §4）。

use serde_json::Value;

use super::{ChangeSet, Session};
use crate::edit::history::{ProjectSettings, Step, StepLabel};
use crate::settings::{self, Layer, schema};

/// 為什麼不改。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectSettingRefusal {
    /// 只能檢視的專案
    ReadOnly,
    /// 不是能被專案覆寫的鍵（settings §4）
    NotOverridable,
    /// 值不合那個鍵的型別或範圍
    Invalid,
    /// 什麼都沒變
    Unchanged,
}

impl Session {
    /// 專案覆寫的設定（照原樣）。
    pub fn project_settings(&self) -> &ProjectSettings {
        &self.project_settings
    }

    /// 專案這一層（驗證過、認得的鍵）：疊在使用者全域那一層後面（settings §4）。
    pub fn project_layer(&self) -> Layer {
        settings::parse_project(&Value::Object(self.project_settings.clone())).layer
    }

    /// 一次改幾個專案覆寫：`(表格, 鍵, Some(值)＝只用在本專案 | None＝改回跟隨全域)`；一個復原步驟。
    pub fn set_project_settings(
        &mut self,
        changes: &[(String, String, Option<Value>)],
    ) -> Result<ChangeSet, ProjectSettingRefusal> {
        if self.read_only().is_some() {
            return Err(ProjectSettingRefusal::ReadOnly);
        }
        let before = self.project_settings.clone();
        let mut after = before.clone();
        for (table, name, value) in changes {
            if !schema::key(table, name).is_some_and(|k| k.project) {
                return Err(ProjectSettingRefusal::NotOverridable);
            }
            match value {
                Some(v) => {
                    let mut one = serde_json::Map::new();
                    one.insert(name.clone(), v.clone());
                    let mut probe = serde_json::Map::new();
                    probe.insert(table.clone(), Value::Object(one));
                    let layer = settings::parse_project(&Value::Object(probe)).layer;
                    if !layer
                        .values
                        .contains_key(&vec![table.clone(), name.clone()])
                    {
                        return Err(ProjectSettingRefusal::Invalid);
                    }
                    let t = after
                        .entry(table.clone())
                        .or_insert_with(|| Value::Object(serde_json::Map::new()));
                    if !t.is_object() {
                        // 看不懂的表格（不是物件）：換成物件（原本的值本來就不會被採用）
                        *t = Value::Object(serde_json::Map::new());
                    }
                    if let Value::Object(m) = t {
                        m.insert(name.clone(), v.clone());
                    }
                }
                None => {
                    let empty = match after.get_mut(table) {
                        Some(Value::Object(m)) => {
                            m.remove(name);
                            m.is_empty()
                        }
                        _ => false,
                    };
                    if empty {
                        after.remove(table);
                    }
                }
            }
        }
        if after == before {
            return Err(ProjectSettingRefusal::Unchanged);
        }
        self.project_settings = after.clone();
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "project_setting",
                at: None,
                value: None,
                count: changes.len(),
            },
            patches: Vec::new(),
            meta: None,
            singers: None,
            tracks: None,
            settings: Some(Box::new((before, after))),
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        Ok(self.change_set(Vec::new(), false))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::open_project;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::{Settings, Value as SValue};
    use serde_json::json;

    fn change(t: &str, k: &str, v: Option<Value>) -> (String, String, Option<Value>) {
        (t.to_string(), k.to_string(), v)
    }

    #[test]
    fn overrides_are_undoable_saved_and_layered() {
        let mut s = Session::new_empty();
        assert!(!s.dirty());
        s.set_project_settings(&[
            change("output", "format", Some(json!("srt"))),
            change("timing", "stall_autofill_offset_ms", Some(json!(60))),
        ])
        .unwrap();
        assert!(s.dirty());
        assert_eq!(s.history.undo_label().unwrap().kind, "project_setting");
        // 疊在全域後面
        let global = Settings::default();
        let resolved = Settings::resolve(&[&Layer::default(), &s.project_layer()]);
        assert_ne!(resolved, global);
        assert_eq!(
            s.project_layer().get(&["output", "format"]),
            Some(&SValue::Str("srt".into()))
        );
        // 復原、重做
        s.undo().unwrap();
        assert!(s.project_settings().is_empty());
        s.redo().unwrap();
        assert_eq!(s.project_settings()["output"]["format"], json!("srt"));
        // 改回跟隨全域：空的表格拿掉
        s.set_project_settings(&[change("output", "format", None)])
            .unwrap();
        assert!(s.project_settings().get("output").is_none());
        // 存成專案再讀回
        let bytes = s.project_bytes().unwrap();
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let back =
            Session::from_project(open_project(&host, &Settings::default(), &bytes).unwrap());
        assert_eq!(
            back.project_settings()["timing"]["stall_autofill_offset_ms"],
            json!(60)
        );
    }

    #[test]
    fn refuses_keys_that_cannot_be_overridden_and_bad_values() {
        let mut s = Session::new_empty();
        assert_eq!(
            s.set_project_settings(&[change("general", "appearance", Some(json!("dark")))]),
            Err(ProjectSettingRefusal::NotOverridable)
        );
        assert_eq!(
            s.set_project_settings(&[change("conventions", "recognize_split", Some(json!(false)))]),
            Err(ProjectSettingRefusal::NotOverridable)
        );
        assert_eq!(
            s.set_project_settings(&[change("output", "newline", Some(json!("lf-cr")))]),
            Err(ProjectSettingRefusal::Invalid)
        );
        assert_eq!(
            s.set_project_settings(&[change("output", "newline", None)]),
            Err(ProjectSettingRefusal::Unchanged)
        );
        assert!(!s.dirty());
    }
}
